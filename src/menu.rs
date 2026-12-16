//! Original match-setup navigation. It selects manifests, never runs character scripts.
use crate::{audio::AudioSettings, catalog::Catalog};

pub const COLUMNS: usize = 12;
pub const ROSTER_ROWS: usize = 8;
pub const STAGE_ROWS: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Home,
    FighterOne,
    FighterTwo,
    Stage,
    Review,
    Options,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Move,
    Confirm,
    Cancel,
    Studio,
    Workbench,
    Exit,
}

pub struct Menu {
    pub screen: Screen,
    pub cursor: usize,
    pub fighters: [Option<usize>; 2],
    pub fighter_palettes: [Option<u16>; 2],
    pub palette: Option<u16>,
    pub stage: Option<usize>,
    pub status: String,
    pub cues: bool,
    pub animate: bool,
    pub audio: AudioSettings,
}

impl Default for Menu {
    fn default() -> Self {
        Self {
            screen: Screen::Home,
            cursor: 0,
            fighters: [None; 2],
            fighter_palettes: [None; 2],
            palette: None,
            stage: None,
            status: String::new(),
            cues: true,
            animate: true,
            audio: AudioSettings::default(),
        }
    }
}

impl Menu {
    pub fn count(&self, catalog: &Catalog) -> usize {
        match self.screen {
            Screen::Home => 4,
            Screen::FighterOne | Screen::FighterTwo => catalog
                .grid_cells
                .unwrap_or(0)
                .max(catalog.slots.len())
                .min(16_384),
            Screen::Stage => catalog.stages.len(),
            Screen::Review => 1,
            Screen::Options => 4,
        }
    }

    pub fn select(&mut self, catalog: &Catalog, index: usize) -> Outcome {
        if index < self.count(catalog) && index != self.cursor {
            self.cursor = index;
            self.palette = None;
            self.status.clear();
            Outcome::Move
        } else {
            Outcome::None
        }
    }

    pub fn move_by(&mut self, catalog: &Catalog, delta: isize) -> Outcome {
        let count = self.count(catalog);
        if count == 0 {
            return Outcome::None;
        }
        // Keep empty/stale positions navigable; only confirmed available definitions are selected.
        let next = (self.cursor as isize + delta).rem_euclid(count as isize) as usize;
        self.select(catalog, next)
    }

    fn change(&mut self, screen: Screen, cursor: usize) {
        self.screen = screen;
        self.cursor = cursor;
        self.palette = None;
        self.status.clear();
    }

    pub fn confirm(&mut self, catalog: &Catalog) -> Outcome {
        match self.screen {
            Screen::Home => match self.cursor {
                0 => {
                    self.fighters = [None; 2];
                    self.fighter_palettes = [None; 2];
                    self.stage = None;
                    self.change(Screen::FighterOne, 0);
                }
                1 => return Outcome::Studio,
                2 => self.change(Screen::Options, 0),
                _ => return Outcome::Exit,
            },
            Screen::FighterOne | Screen::FighterTwo => {
                let Some(_) = catalog
                    .slots
                    .get(self.cursor)
                    .filter(|s| !s.empty && s.resolved.is_some())
                else {
                    self.status = "Slot unavailable. Choose an installed fighter.".into();
                    return Outcome::None;
                };
                if self.screen == Screen::FighterOne {
                    self.fighters[0] = Some(self.cursor);
                    self.fighter_palettes[0] = self.palette;
                    self.change(Screen::FighterTwo, 0);
                } else {
                    self.fighters[1] = Some(self.cursor);
                    self.fighter_palettes[1] = self.palette;
                    self.change(Screen::Stage, 0);
                }
            }
            Screen::Stage => {
                if catalog
                    .stages
                    .get(self.cursor)
                    .is_none_or(|s| s.resolved.is_none())
                {
                    self.status = "Stage unavailable. Choose an installed stage.".into();
                    return Outcome::None;
                }
                self.stage = Some(self.cursor);
                self.change(Screen::Review, 0);
            }
            Screen::Review => {
                if self.fighters.iter().all(|&i| {
                    i.and_then(|i| catalog.slots.get(i))
                        .is_some_and(|s| !s.empty && s.resolved.is_some())
                }) && self
                    .stage
                    .and_then(|i| catalog.stages.get(i))
                    .is_some_and(|s| s.resolved.is_some())
                {
                    return Outcome::Workbench;
                }
                self.status = "Select two installed fighters and an arena.".into();
                return Outcome::None;
            }
            Screen::Options => match self.cursor {
                0 => self.cues = !self.cues,
                1 => self.animate = !self.animate,
                2 => self.audio.music = if self.audio.music == 0 { 65 } else { 0 },
                _ => self.audio.effects = if self.audio.effects == 0 { 80 } else { 0 },
            },
        }
        Outcome::Confirm
    }

    pub fn option_adjust(&mut self, delta: i16) -> Option<Outcome> {
        if self.screen == Screen::Options && self.cursor >= 2 {
            self.audio.adjust(self.cursor == 2, delta);
            Some(Outcome::Move)
        } else {
            None
        }
    }
    pub fn back(&mut self) -> Outcome {
        match self.screen {
            Screen::Home => return Outcome::Exit,
            Screen::FighterOne | Screen::Options => self.change(Screen::Home, 0),
            Screen::FighterTwo => {
                self.change(Screen::FighterOne, self.fighters[0].unwrap_or(0));
                self.palette = self.fighter_palettes[0];
            }
            Screen::Stage => {
                self.change(Screen::FighterTwo, self.fighters[1].unwrap_or(0));
                self.palette = self.fighter_palettes[1];
            }
            Screen::Review => self.change(Screen::Stage, self.stage.unwrap_or(0)),
        }
        Outcome::Cancel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Slot, Stage};
    use std::path::PathBuf;
    #[test]
    fn missing_slots_are_preserved_and_disabled() {
        let catalog = Catalog {
            motif: PathBuf::new(),
            sprite_archive: None,
            name: "Original fixture".into(),
            grid_cells: Some(4),
            slots: vec![
                Slot {
                    reference: "stale".into(),
                    order: None,
                    empty: false,
                    resolved: None,
                },
                Slot {
                    reference: "hero".into(),
                    order: Some(1),
                    empty: false,
                    resolved: Some("hero.def".into()),
                },
            ],
            stages: vec![Stage {
                reference: "arena".into(),
                resolved: Some("arena.def".into()),
            }],
        };
        let mut menu = Menu::default();
        assert_eq!(menu.confirm(&catalog), Outcome::Confirm);
        assert_eq!(menu.count(&catalog), 4);
        assert_eq!(menu.confirm(&catalog), Outcome::None);
        menu.select(&catalog, 1);
        menu.palette = Some(2);
        assert_eq!(menu.confirm(&catalog), Outcome::Confirm);
        assert_eq!(menu.fighters[0], Some(1));
        assert_eq!(menu.fighter_palettes[0], Some(2));
        assert_eq!(menu.palette, None);
        menu.select(&catalog, 3);
        assert_eq!(menu.confirm(&catalog), Outcome::None);
        menu.select(&catalog, 1);
        menu.palette = Some(3);
        menu.confirm(&catalog);
        assert_eq!(menu.fighter_palettes, [Some(2), Some(3)]);
        menu.confirm(&catalog);
        assert_eq!(menu.screen, Screen::Review);
        assert_eq!(menu.stage, Some(0));
        assert_eq!(menu.confirm(&catalog), Outcome::Workbench);
        assert_eq!(menu.screen, Screen::Review);
        assert_eq!(menu.back(), Outcome::Cancel);
        assert_eq!(menu.screen, Screen::Stage);
        menu.back();
        assert_eq!(menu.palette, Some(3));
        menu.back();
        assert_eq!(menu.palette, Some(2));
        menu.select(&catalog, 0);
        assert_eq!(menu.palette, None);
    }
}
