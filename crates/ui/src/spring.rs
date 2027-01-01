//! Springs that can be interrupted at any time: changing the goal keeps position and velocity.

use gpui::{SpringConfig, SpringState};

/// How a spring moves: stiffness and damping ratio, mass 1. The values are the ones of `docs/design.md`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tune {
    pub stiffness: f32,
    pub ratio: f32,
}

impl Tune {
    pub const PICTURE: Self = Self::new(120., 0.95);
    pub const PICTURE_LAUNCH: Self = Self::new(38., 1.);
    pub const STILL: Self = Self::new(85., 0.92);
    pub const TITLE: Self = Self::new(170., 0.88);
    pub const DRAWER: Self = Self::new(190., 0.82);
    pub const RAIL: Self = Self::new(300., 0.76);
    pub const PANEL: Self = Self::new(320., 0.8);
    pub const NAV: Self = Self::new(300., 0.72);
    pub const SCROLL: Self = Self::new(260., 0.95);
    // The line of time: how thick, where it bends, how much, and the images that fan out.
    pub const LINE: Self = Self::new(260., 0.8);
    pub const LINE_AT: Self = Self::new(420., 0.82);
    pub const LINE_BEND: Self = Self::new(300., 0.3);
    pub const FAN: Self = Self::new(170., 0.8);
    /// Controls of the player that come and go.
    pub const CONTROLS: Self = Self::new(90., 1.);
    /// Opacities: quick, and never past their goal.
    pub const FADE: Self = Self::new(320., 1.);
    /// What sinks under the button of the mouse.
    pub const PRESS: Self = Self::new(900., 1.);
    /// What leaves the place where something else comes in, and menus, which are read at once.
    pub const LEAVE: Self = Self::new(1500., 1.);

    pub const fn new(stiffness: f32, ratio: f32) -> Self {
        Self { stiffness, ratio }
    }

    /// Posters follow each other: the further one is, the softer.
    pub fn poster(index: usize) -> Self {
        Self::new((210. - 3. * index as f32).max(120.), 0.92)
    }

    pub fn scene(index: usize) -> Self {
        Self::new((200. - 9. * index as f32).max(90.), 0.92)
    }

    /// Whether it only moves opacities, which those who ask for less motion keep.
    fn fades(self) -> bool {
        [Self::FADE, Self::CONTROLS, Self::LEAVE].contains(&self)
    }

    fn config(self) -> SpringConfig {
        SpringConfig::new(self.stiffness, 2. * self.ratio * self.stiffness.sqrt(), 1.)
    }
}

/// One animated number.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub tune: Tune,
    pub goal: f32,
    state: SpringState,
    /// Distance to the goal, and speed in natural units, under which it is at rest.
    epsilon: f32,
}

impl Spring {
    /// At rest at `value`. `epsilon` is the smallest difference that shows: 0.05 for pixels, 0.002 for ratios.
    pub fn new(value: f32, tune: Tune, epsilon: f32) -> Self {
        Self { tune, goal: value, state: SpringState { position: value, velocity: 0. }, epsilon }
    }

    pub fn px(value: f32, tune: Tune) -> Self {
        Self::new(value, tune, 0.05)
    }

    pub fn unit(value: f32, tune: Tune) -> Self {
        Self::new(value, tune, 0.002)
    }

    pub fn get(&self) -> f32 {
        self.state.position
    }

    pub fn velocity(&self) -> f32 {
        self.state.velocity
    }

    /// Between 0 and 1, for an opacity whose spring may overshoot.
    pub fn alpha(&self) -> f32 {
        self.state.position.clamp(0., 1.)
    }

    pub fn jump(&mut self, value: f32) {
        self.goal = value;
        self.state = SpringState { position: value, velocity: 0. };
    }

    /// Adds speed, in units per second: the release of a drag, or a small push.
    pub fn kick(&mut self, velocity: f32) {
        self.state.velocity += velocity;
    }

    /// Moves the origin: position and goal change together, speed stays.
    pub fn shift(&mut self, by: f32) {
        self.goal += by;
        self.state.position += by;
    }

    pub fn at_rest(&self) -> bool {
        self.state.position == self.goal && self.state.velocity == 0.
    }

    /// Moves by `dt` seconds. Returns whether it still moves. With `reduced` motion, only what fades takes any time, and
    /// never a long one.
    pub fn step(&mut self, dt: f32, reduced: bool) -> bool {
        if self.at_rest() {
            return false;
        }
        let slow = reduced && self.tune == Tune::CONTROLS;
        let config = if slow { Tune::FADE } else { self.tune }.config();
        if reduced && !self.tune.fades() || config.is_settled(self.state, self.goal, self.epsilon) {
            self.jump(self.goal);
            return false;
        }
        self.state = config.step(self.state, self.goal, dt);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(spring: &mut Spring, seconds: f32) {
        for _ in 0..(seconds * 120.) as usize {
            spring.step(1. / 120., false);
        }
    }

    #[test]
    fn turning_back_halfway_never_jumps() {
        let mut spring = Spring::px(0., Tune::STILL);
        spring.goal = 1000.;
        run(&mut spring, 0.12);
        let (before, speed) = (spring.get(), spring.velocity());
        assert!(before > 50. && before < 950., "{before}");
        spring.goal = 0.;
        assert_eq!((spring.get(), spring.velocity()), (before, speed));
        spring.step(1. / 120., false);
        assert!((spring.get() - before).abs() < speed / 100., "one frame moves by about speed × dt");
        run(&mut spring, 4.);
        assert!(spring.at_rest() && spring.get() == 0.);
    }

    #[test]
    fn frame_rate_does_not_change_the_path() {
        let (mut slow, mut fast) = (Spring::px(0., Tune::DRAWER), Spring::px(0., Tune::DRAWER));
        slow.goal = 500.;
        fast.goal = 500.;
        (0..3).for_each(|_| _ = slow.step(1. / 30., false));
        (0..12).for_each(|_| _ = fast.step(1. / 120., false));
        assert!((slow.get() - fast.get()).abs() < 0.1);
    }

    #[test]
    fn reduced_motion_goes_straight_to_the_goal() {
        let mut spring = Spring::px(0., Tune::DRAWER);
        spring.goal = 10.;
        assert!(!spring.step(0.001, true));
        assert_eq!(spring.get(), 10.);
    }

    #[test]
    fn reduced_motion_keeps_short_fades() {
        for tune in [Tune::FADE, Tune::CONTROLS] {
            let mut spring = Spring::unit(0., tune);
            spring.goal = 1.;
            assert!(spring.step(0.016, true) && spring.get() < 0.5);
            (0..20).for_each(|_| _ = spring.step(0.016, true));
            assert!(spring.get() > 0.95, "over after a third of a second: {}", spring.get());
        }
    }
}
