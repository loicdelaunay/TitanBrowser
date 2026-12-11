//! Défilement fluide : un cran de molette ne fait pas sauter la page d'un
//! coup, il est réparti sur quelques images avec une décélération.
//!
//! Les pavés tactiles envoient déjà des déplacements fins en pixels : ils ne
//! passent pas par ici.

use std::time::{Duration, Instant};

/// Constante de temps de la décélération : ~95 % du chemin est parcouru en
/// trois fois cette durée.
const TIME_CONSTANT: Duration = Duration::from_millis(55);
/// En dessous, le reste est appliqué d'un coup.
const MIN_STEP: f64 = 0.5;

#[derive(Debug, Default)]
pub struct SmoothScroll {
    remaining_x: f64,
    remaining_y: f64,
    last_step: Option<Instant>,
}

impl SmoothScroll {
    pub fn is_active(&self) -> bool {
        self.last_step.is_some()
    }

    /// Ajoute un déplacement à parcourir. Des crans rapprochés s'additionnent.
    pub fn push(&mut self, dx: f64, dy: f64, now: Instant) {
        // Changer de sens annule ce qui restait dans l'autre.
        if dy.signum() != self.remaining_y.signum() && self.remaining_y != 0.0 && dy != 0.0 {
            self.remaining_y = 0.0;
        }
        if dx.signum() != self.remaining_x.signum() && self.remaining_x != 0.0 && dx != 0.0 {
            self.remaining_x = 0.0;
        }
        self.remaining_x += dx;
        self.remaining_y += dy;
        if self.last_step.is_none() {
            self.last_step = Some(now);
        }
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// Part du déplacement à appliquer maintenant, ou `None` si rien n'est à
    /// faire. L'animation s'arrête quand le reste devient négligeable.
    pub fn step(&mut self, now: Instant) -> Option<(f64, f64)> {
        let last = self.last_step?;
        let elapsed = now.saturating_duration_since(last).as_secs_f64();
        if elapsed <= 0.0 {
            return None;
        }
        self.last_step = Some(now);
        let fraction = 1.0 - (-elapsed / TIME_CONSTANT.as_secs_f64()).exp();
        let mut dx = self.remaining_x * fraction;
        let mut dy = self.remaining_y * fraction;
        if (self.remaining_x - dx).abs() < MIN_STEP && (self.remaining_y - dy).abs() < MIN_STEP {
            dx = self.remaining_x;
            dy = self.remaining_y;
            self.stop();
        } else {
            self.remaining_x -= dx;
            self.remaining_y -= dy;
        }
        (dx != 0.0 || dy != 0.0).then_some((dx, dy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(scroll: &mut SmoothScroll, start: Instant, frames: u32) -> (f64, f64, u32) {
        let (mut x, mut y, mut steps) = (0.0, 0.0, 0);
        for frame in 1..=frames {
            if let Some((dx, dy)) = scroll.step(start + Duration::from_millis(8 * frame as u64)) {
                x += dx;
                y += dy;
                steps += 1;
            }
        }
        (x, y, steps)
    }

    #[test]
    fn a_notch_is_spread_over_several_frames_and_fully_applied() {
        let start = Instant::now();
        let mut scroll = SmoothScroll::default();
        scroll.push(0.0, -76.0, start);
        let (x, y, steps) = run(&mut scroll, start, 200);
        assert_eq!(x, 0.0);
        assert!((y + 76.0).abs() < 1e-9, "{y}");
        assert!(steps > 5, "{steps} étapes");
        assert!(!scroll.is_active());
    }

    #[test]
    fn the_motion_decelerates() {
        let start = Instant::now();
        let mut scroll = SmoothScroll::default();
        scroll.push(0.0, 100.0, start);
        let first = scroll.step(start + Duration::from_millis(8)).unwrap().1;
        let second = scroll.step(start + Duration::from_millis(16)).unwrap().1;
        assert!(first > second && second > 0.0);
    }

    #[test]
    fn notches_add_up_and_reversing_cancels() {
        let start = Instant::now();
        let mut scroll = SmoothScroll::default();
        scroll.push(0.0, 50.0, start);
        scroll.push(0.0, 50.0, start);
        let (_, y, _) = run(&mut scroll, start, 200);
        assert!((y - 100.0).abs() < 1e-9);

        scroll.push(0.0, 50.0, start);
        scroll.push(0.0, -30.0, start);
        let (_, y, _) = run(&mut scroll, start, 200);
        assert!((y + 30.0).abs() < 1e-9, "{y}");
    }

    #[test]
    fn idle_scroller_does_nothing() {
        let mut scroll = SmoothScroll::default();
        assert!(scroll.step(Instant::now()).is_none());
        assert!(!scroll.is_active());
    }
}
