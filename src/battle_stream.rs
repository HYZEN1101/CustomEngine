//! Bounded off-thread fallback for actual live AIR frames.
use crate::preview_ui::sprite_bitmap;
use custom_engine::{
    battle::{SINGLE_SPRITE_BYTES, STREAM_SPRITE_BYTES, StreamedVisuals},
    sprite_file::{ArchiveCache, Id, SpriteFile},
    stage_scene::Bitmap,
};
use std::{
    collections::{BTreeSet, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread::{self, JoinHandle},
};
const QUEUE: usize = 32;
// One decoder per archive. Stop before starting another image once
// outstanding payloads reach 4 MiB (one final image can exceed this).
const WATERMARK: usize = 4 * 1024 * 1024;
const IN_FLIGHT: usize = 8;
const FAILED: usize = 512;
type Reply = (Id, Result<(Bitmap, bool), String>);
#[derive(Default)]
struct Jobs {
    queue: VecDeque<Id>,
    active: BTreeSet<Id>,
    outstanding: usize,
    stop: bool,
}
pub struct SpriteStream {
    jobs: Arc<(Mutex<Jobs>, Condvar)>,
    rx: Option<Receiver<Reply>>,
    worker: Option<JoinHandle<()>>,
    failed: BTreeSet<Id>,
    closed: bool,
    pub visuals: StreamedVisuals,
    reported: usize,
}
impl SpriteStream {
    pub fn start(path: PathBuf, archives: Arc<ArchiveCache>, palettes: bool) -> Self {
        let mut sprite_file: Option<SpriteFile> = None;
        Self::spawn(move |id| {
            if sprite_file.is_none() {
                sprite_file = Some(archives.open(&path)?.0);
            }
            let file = sprite_file.as_mut().unwrap();
            let index = file.find(id).ok_or("Action sprite missing from archive")?;
            let recolor = palettes && file.uses_character_palette(index);
            sprite_bitmap(file, index).map(|bitmap| (bitmap, recolor))
        })
    }
    fn spawn(
        mut decode: impl FnMut(Id) -> Result<(Bitmap, bool), String> + Send + 'static,
    ) -> Self {
        let jobs = Arc::new((Mutex::new(Jobs::default()), Condvar::new()));
        let shared = jobs.clone();
        let (results, rx) = mpsc::sync_channel::<Reply>(IN_FLIGHT);
        let worker = thread::spawn(move || {
            loop {
                let id = {
                    let (lock, wake) = &*shared;
                    let mut j = lock.lock().unwrap();
                    while !j.stop
                        && (j.queue.is_empty()
                            || j.active.len() >= IN_FLIGHT
                            || j.outstanding >= WATERMARK)
                    {
                        j = wake.wait(j).unwrap();
                    }
                    if j.stop {
                        break;
                    }
                    let id = j.queue.pop_front().unwrap();
                    j.active.insert(id);
                    id
                };
                let output = decode(id).and_then(|(bitmap, recolor)| {
                    if bitmap.bytes() > SINGLE_SPRITE_BYTES {
                        Err("Streamed sprite exceeds byte budget".into())
                    } else {
                        Ok((bitmap, recolor))
                    }
                });
                if let Ok((bitmap, _)) = &output {
                    shared.0.lock().unwrap().outstanding += bitmap.bytes();
                }
                if results.send((id, output)).is_err() {
                    break;
                }
            }
        });
        Self {
            jobs,
            rx: Some(rx),
            worker: Some(worker),
            failed: BTreeSet::new(),
            closed: false,
            visuals: StreamedVisuals::default(),
            reported: 0,
        }
    }
    pub fn missing(&self, id: Id) -> bool {
        self.closed || self.failed.contains(&id)
    }
    /// Replace speculative work each render. The current visible frame of
    /// both roots comes first.
    pub fn request(&mut self, ids: &[Id]) {
        if self.closed {
            return;
        }
        let mut wanted = VecDeque::new();
        // Touch in reverse priority so speculative frames go cold first.
        // Leave room for incoming decodes instead of endlessly reloading
        // the tail of a working set larger than the cache.
        let mut resident = 0;
        let mut keep = Vec::new();
        for &id in ids {
            if let Some(bytes) = self.visuals.resident_bytes(id) {
                resident += bytes;
                keep.push(id);
                if resident >= STREAM_SPRITE_BYTES - WATERMARK {
                    break;
                }
                continue;
            }
            if self.failed.contains(&id) || wanted.contains(&id) {
                continue;
            }
            if wanted.len() < QUEUE {
                wanted.push_back(id);
            }
        }
        for id in keep.into_iter().rev() {
            self.visuals.touch(id);
        }
        let (lock, wake) = &*self.jobs;
        let mut j = lock.lock().unwrap();
        wanted.retain(|id| !j.active.contains(id));
        j.queue = wanted;
        wake.notify_one();
    }
    pub fn poll(&mut self, mut warning: impl FnMut(String)) -> bool {
        let mut changed = false;
        for _ in 0..IN_FLIGHT {
            match self.rx.as_ref().unwrap().try_recv() {
                Ok((id, result)) => {
                    let bytes = result.as_ref().map_or(0, |(b, _)| b.bytes());
                    match result
                        .and_then(|(bitmap, recolor)| self.visuals.insert(id, bitmap, recolor))
                    {
                        Ok(()) => changed = true,
                        Err(e) => {
                            if self.failed.len() >= FAILED {
                                self.closed = true;
                            } else {
                                self.failed.insert(id);
                            }
                            if self.reported < 16 {
                                self.reported += 1;
                                warning(format!("Battle streamed sprite {},{}: {e}", id.0, id.1));
                            }
                        }
                    }
                    let (lock, wake) = &*self.jobs;
                    let mut j = lock.lock().unwrap();
                    j.outstanding -= bytes;
                    j.active.remove(&id);
                    if self.closed {
                        j.stop = true;
                        j.queue.clear();
                    }
                    wake.notify_one();
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.closed = true;
                    break;
                }
            }
        }
        changed
    }
}
impl Drop for SpriteStream {
    fn drop(&mut self) {
        {
            let (lock, wake) = &*self.jobs;
            let mut j = lock.lock().unwrap();
            j.stop = true;
            j.queue.clear();
            wake.notify_one();
        }
        self.rx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::{Duration, Instant},
    };
    #[test]
    #[ignore = "requires local CE_COMPAT_ROOT character archive"]
    fn local_akuma_pillar_stream() {
        use custom_engine::{catalog::Def, scene::animations};
        let dir = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap()).join("chars/AkumaHY");
        let air = animations(&Def::load(&dir.join("gouki.air")).unwrap());
        let mut stream = SpriteStream::start(
            dir.join("gouki.sff"),
            Arc::new(ArchiveCache::default()),
            false,
        );
        // Match the workbench's four-frame literal Explod prefetch during
        // the transformation. Account for cold SFF indexing separately.
        let actions = [2633, 2632, 2630, 2631, 2626, 2634, 2628, 2629];
        let mut warm = Vec::new();
        for n in 0..4 {
            for action in actions {
                if let Some(s) = air[&action].frames[n].sprite {
                    warm.push(Id(s.0, s.1));
                }
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        stream.request(&warm);
        while !warm.iter().all(|&id| stream.visuals.has(id)) {
            stream.poll(|message| panic!("{message}"));
            assert!(Instant::now() < deadline, "prefetch timed out");
            thread::sleep(Duration::from_millis(2));
        }
        let mut gaps = Vec::new();
        let mut held = 0;
        let mut errors = Vec::new();
        for t in 0..90 {
            stream.poll(|message| errors.push(message));
            let mut ids = Vec::new();
            for ahead in 0..=12 {
                for action in actions {
                    let animation = &air[&action];
                    if animation.finite_duration().is_some_and(|d| t + ahead >= d) {
                        continue;
                    }
                    if let Some(s) = animation.frame_at(t + ahead).sprite {
                        let id = Id(s.0, s.1);
                        if !ids.contains(&id) {
                            ids.push(id)
                        }
                        if matches!(action, 2632 | 2634 | 2628 | 2629)
                            && ahead == 0
                            && !stream.visuals.has(id)
                        {
                            let sample = crate::battle_ui::effect_sample(animation, t, |id| {
                                Some(stream.visuals.has(id))
                            });
                            if sample == t {
                                gaps.push((t, action))
                            } else {
                                held += 1
                            }
                        }
                    }
                }
            }
            stream.request(&ids);
            thread::sleep(Duration::from_micros(16667));
        }
        eprintln!(
            "Prefetched pillar playback: {gaps:?} missing samples (tick, action), {held} bridged ticks"
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert!(gaps.is_empty(), "mid-effect dropout");
    }
    #[test]
    fn layered_effect_frames_can_decode_before_next_render_poll() {
        let completed = Arc::new(AtomicUsize::new(0));
        let count = completed.clone();
        let mut stream = SpriteStream::spawn(move |id| {
            let result = Bitmap::rgba(4, 4, (0, 0), vec![id.0 as u8; 64]).map(|b| (b, false));
            count.fetch_add(1, Ordering::Relaxed);
            result
        });
        let ids: Vec<_> = (0..=IN_FLIGHT).map(|n| Id(1, n as u16)).collect();
        stream.request(&ids);
        let deadline = Instant::now() + Duration::from_secs(2);
        while completed.load(Ordering::Relaxed) < IN_FLIGHT {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(completed.load(Ordering::Relaxed), IN_FLIGHT);
        while !stream.visuals.has(ids[IN_FLIGHT]) {
            stream.poll(|_| {});
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        assert!(ids.iter().all(|&id| stream.visuals.has(id)));
    }
    #[test]
    fn bounded_stream_loads_deduplicates_and_recovers_missing_art() {
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let mut stream = SpriteStream::spawn(move |id| {
            count.fetch_add(1, Ordering::Relaxed);
            if id.0 == 9 {
                return Err("missing".into());
            }
            Bitmap::rgba(4, 4, (0, 0), vec![id.0 as u8; 64]).map(|b| (b, false))
        });
        let good = Id(5, 1);
        let bad = Id(9, 1);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !stream.visuals.has(good) || !stream.missing(bad) {
            stream.request(&[good, bad, good]);
            stream.poll(|_| {});
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        for _ in 0..10 {
            stream.request(&[good, bad]);
        }
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        assert_eq!(stream.visuals.count(), 1);
    }
}
