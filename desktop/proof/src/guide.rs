//! A made-up guide. Nothing is stored: a row is worked out when it is asked for.

use std::cell::Cell as StdCell;

use slint::{Model, ModelNotify, ModelRc, ModelTracker, SharedString, VecModel};

use crate::{Cell, GuideRow};

pub const CHANNELS: usize = 20_000;
pub const DAYS: u32 = 7;
/// How much time the guide shows across.
pub const SPAN_MIN: u32 = 120;

const LENGTHS: [u32; 4] = [30, 60, 45, 105];
const TITLES: [&str; 7] = ["News", "Drama", "Quiz", "Football", "Film", "Cookery", "Documentary"];

/// Minutes from the guide's start.
pub struct Programme {
    pub title: String,
    pub start_min: u32,
    pub len_min: u32,
}

/// What `channel` shows between `from_min` and `from_min + span_min`. LENGTHS adds up to 4 hours, so every day starts afresh at midnight.
pub fn programmes(channel: usize, from_min: u32, span_min: u32) -> Vec<Programme> {
    let end = (from_min + span_min).min(DAYS * 1440);
    let block: u32 = LENGTHS.iter().sum();
    let mut out = Vec::new();
    let mut start = from_min / block * block;
    let mut n = (start / block) as usize * LENGTHS.len();
    while start < end {
        let len_min = LENGTHS[(n + channel) % LENGTHS.len()];
        if start + len_min > from_min {
            out.push(Programme { title: format!("{} {}", TITLES[(n + channel) % TITLES.len()], n + 1), start_min: start, len_min });
        }
        start += len_min;
        n += 1;
    }
    out
}

#[derive(Default)]
pub struct GuideModel {
    from_min: StdCell<u32>,
    notify: ModelNotify,
}

impl GuideModel {
    pub fn set_from(&self, from_min: u32) {
        self.from_min.set(from_min);
        self.notify.reset();
    }
}

impl Model for GuideModel {
    type Data = GuideRow;

    fn row_count(&self) -> usize {
        CHANNELS
    }

    fn row_data(&self, row: usize) -> Option<GuideRow> {
        if row >= CHANNELS {
            return None;
        }
        let from = self.from_min.get();
        let share = |min: u32| min.saturating_sub(from).min(SPAN_MIN) as f32 / SPAN_MIN as f32;
        let cells: Vec<Cell> = programmes(row, from, SPAN_MIN)
            .into_iter()
            .map(|p| {
                let x = share(p.start_min);
                Cell { title: p.title.into(), x, w: share(p.start_min + p.len_min) - x }
            })
            .collect();
        Some(GuideRow { number: row as i32 + 1, name: SharedString::from(format!("Channel {}", row + 1)), cells: ModelRc::new(VecModel::from(cells)) })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programmes_cover_the_span_without_gaps() {
        for ch in [0, 1, 19_999] {
            let p = programmes(ch, 600, 120);
            assert!(p[0].start_min <= 600);
            assert!(p.last().map(|l| l.start_min + l.len_min).unwrap() >= 720);
            assert!(p.windows(2).all(|w| w[0].start_min + w[0].len_min == w[1].start_min));
        }
    }

    #[test]
    fn same_question_same_answer() {
        let t = |f| programmes(7, f, 120).into_iter().map(|p| (p.start_min, p.title)).collect::<Vec<_>>();
        assert_eq!(t(600), t(600));
        assert!(t(630).iter().any(|x| t(600).contains(x)));
    }

    #[test]
    fn stops_at_the_end_of_the_week() {
        assert!(programmes(0, DAYS * 1440, 120).is_empty());
    }
}
