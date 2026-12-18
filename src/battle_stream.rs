//! Bounded off-thread fallback for actual live AIR frames.
use crate::preview_ui::sprite_bitmap;
use custom_engine::{
    battle::{STREAM_SPRITE_BYTES, StreamedVisuals},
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
const QUEUE: usize = 8;
const FAILED: usize = 512;
type Reply = (Id, Result<(Bitmap, bool), String>);
#[derive(Default)]
struct Jobs {
    queue: VecDeque<Id>,
    active: Option<Id>,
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
        let (results, rx) = mpsc::sync_channel::<Reply>(1);
        let worker = thread::spawn(move || {
            loop {
                let id = {
                    let (lock, wake) = &*shared;
                    let mut j = lock.lock().unwrap();
                    while !j.stop && (j.queue.is_empty() || j.active.is_some()) {
                        j = wake.wait(j).unwrap();
                    }
                    if j.stop {
                        break;
                    }
                    let id = j.queue.pop_front().unwrap();
                    j.active = Some(id);
                    id
                };
                let output = decode(id).and_then(|(bitmap, recolor)| {
                    if bitmap.bytes() > STREAM_SPRITE_BYTES {
                        Err("Streamed sprite exceeds byte budget".into())
                    } else {
                        Ok((bitmap, recolor))
                    }
                });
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
    /// both roots comes first. At most the in-flight decode is obsolete.
    pub fn request(&mut self, ids: &[Id]) {
        if self.closed {
            return;
        }
        let mut wanted = VecDeque::new();
        for &id in ids {
            if self.visuals.touch(id) || self.failed.contains(&id) || wanted.contains(&id) {
                continue;
            }
            if wanted.len() < QUEUE {
                wanted.push_back(id);
            }
        }
        let (lock, wake) = &*self.jobs;
        let mut j = lock.lock().unwrap();
        if let Some(active) = j.active {
            wanted.retain(|id| *id != active);
        }
        j.queue = wanted;
        wake.notify_one();
    }
    pub fn poll(&mut self, mut warning: impl FnMut(String)) -> bool {
        let mut changed = false;
        for _ in 0..4 {
            match self.rx.as_ref().unwrap().try_recv() {
                Ok((id, result)) => {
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
                    j.active = None;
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
