//! Keeps a person's size steady while a scene places them.
//!
//! The spare fourth values of the second and third row of a person's matrix hold their size minus
//! one (Lucia: -0.058, she stands at 94.2 %). The animations are made for size 1, so a scene writes
//! 0 there on every pose. A body editor that holds a size (ModMee) puts its own value back on every
//! step, and the person jumps between the two sizes: they shake.
//!
//! While a scene places somebody with a size of their own, the two values differ by an amount
//! nobody can see (0.04 mm on a metre). ModMee takes only two equal values for a size and leaves
//! such a matrix alone. When the scene lets the person go, they get their own size back.

use crate::rva::{ENT_RIGHT_OFF, entity_skeleton, is_committed_read, is_ped_live, rd, wr};

const FWD_W: usize = 0x1C;
const UP_W: usize = 0x2C;
/// Size 1 for the game, not a size for an editor.
const SET_ASIDE: [f32; 2] = [0.0, 4.0e-5];

fn is_set_aside(w: [f32; 2]) -> bool {
    w[0].abs() < 1.0e-6 && (w[1] - SET_ASIDE[1]).abs() < 1.0e-5
}

/// The two values when they are somebody's own size: not size 1, not ours, not something else.
fn own_size(w: [f32; 2]) -> Option<[f32; 2]> {
    let sane = w.iter().all(|v| v.is_finite() && v.abs() <= 0.3);
    (sane && w.iter().any(|v| v.abs() > 1.0e-4)).then_some(w)
}

unsafe fn read(matrix: usize) -> Option<[f32; 2]> {
    unsafe { Some([rd::<f32>(matrix + FWD_W)?, rd::<f32>(matrix + UP_W)?]) }
}

/// One person's own size for as long as a scene places them.
#[derive(Default)]
pub struct BodySize {
    own: std::cell::Cell<Option<[f32; 2]>>,
    poses: std::cell::Cell<u32>,
    found: std::cell::Cell<u32>,
}

impl BodySize {
    /// What the scene writes into the two values on this pose. `now`: what stands there.
    fn next(&self, now: [f32; 2]) -> [f32; 2] {
        self.poses.set(self.poses.get().saturating_add(1));
        if let Some(w) = own_size(now) {
            self.found.set(self.found.get().saturating_add(1));
            // Two different values may be half of somebody's write: they never replace a noted size.
            if self.own.get().is_none() || w[0] == w[1] {
                self.own.set(Some(w));
            }
        }
        if self.own.get().is_some() { SET_ASIDE } else { [0.0; 2] }
    }

    /// The values for the forward and the up row of `ped`'s matrix on this pose.
    pub unsafe fn for_pose(&self, ped: usize) -> [f32; 2] {
        self.next(unsafe { read(ped + ENT_RIGHT_OFF) }.unwrap_or([0.0; 2]))
    }

    /// The scene lets `ped` go: their own size again, wherever the scene's value went.
    pub fn give_back(&self, ped: usize) {
        let Some(own) = self.own.take() else { return };
        if !is_ped_live(ped) {
            return;
        }
        let part = |at: usize| unsafe { rd::<usize>(at) }.unwrap_or(0);
        let (moved, posed) = (part(ped + 0x28), part(ped + 0x38));
        let parent = entity_skeleton(ped).map_or(0, |s| part(s + 0x08));
        // The game keeps the size in these places of a person and copies it between them.
        let places = [
            ped + ENT_RIGHT_OFF,
            parent,
            moved.wrapping_add(0x160),
            moved.wrapping_add(0x1E0),
            posed.wrapping_add(0x50),
        ];
        let n = unsafe { put_back(own, &places) };
        tracing::info!(
            "intimacy[size] ped={ped:#x}: own size {:.3} set aside for {} poses, set by somebody else {} times meanwhile, given back in {n} place(s)",
            1.0 + own[1],
            self.poses.get(),
            self.found.get().saturating_sub(1)
        );
    }
}

unsafe fn put_back(own: [f32; 2], places: &[usize]) -> usize {
    let mut n = 0;
    for &m in places {
        if is_committed_read(m, 0x40) && unsafe { read(m) }.is_some_and(is_set_aside) {
            unsafe {
                wr(m + FWD_W, own[0]);
                wr(m + UP_W, own[1]);
            }
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    const LUCIA: [f32; 2] = [-0.058, -0.058];

    /// ModMee's `frame_set`: writes the size it holds unless the two values are no size.
    fn editor(w: &mut [f32; 2], want: f32) -> bool {
        let no_size = w.iter().any(|v| !v.is_finite() || v.abs() > 0.3) || (w[0] - w[1]).abs() > 1.0e-5;
        if no_size || (w[0] - want).abs() < 1.0e-5 {
            return false;
        }
        *w = [want; 2];
        true
    }

    #[test]
    fn an_editor_holding_a_size_no_longer_shakes_the_person() {
        // As it was: the scene writes 0, the editor its size, every time.
        let mut w = LUCIA;
        let fights = (0..60).filter(|_| { w = [0.0; 2]; editor(&mut w, -0.058) }).count();
        assert_eq!(fights, 60);

        let (size, mut w) = (BodySize::default(), LUCIA);
        for _ in 0..60 {
            w = size.next(w);
            assert!(!editor(&mut w, -0.058));
            assert!(w.iter().all(|v| v.abs() < 1.0e-4), "size 1 for the game");
        }
        assert_eq!((size.poses.get(), size.found.get()), (60, 1));
    }

    #[test]
    fn people_of_size_one_are_written_as_before() {
        let size = BodySize::default();
        assert_eq!(size.next([0.0; 2]), [0.0; 2]);
        assert_eq!(size.next([f32::NAN, 0.0]), [0.0; 2]);
        assert_eq!(size.next([5.0, 5.0]), [0.0; 2]);
        assert_eq!(size.own.get(), None);
        // Somebody gives them a size in the middle of a scene: set aside from then on.
        assert_eq!(size.next([0.1, 0.1]), SET_ASIDE);
        assert_eq!(size.next(SET_ASIDE), SET_ASIDE);
        assert_eq!(size.own.get(), Some([0.1, 0.1]));
    }

    #[test]
    fn half_a_write_never_replaces_the_noted_size() {
        let size = BodySize::default();
        size.next(LUCIA);
        size.next([-0.058, SET_ASIDE[1]]);
        assert_eq!(size.own.get(), Some(LUCIA));
        size.next([0.02, 0.02]);
        assert_eq!(size.own.get(), Some([0.02, 0.02]));
    }

    #[test]
    fn the_own_size_goes_back_only_where_the_scene_wrote() {
        let mut m = [[0.0f32; 16]; 4];
        for (k, w) in [SET_ASIDE, [0.0, 4.004e-5], [-0.2, -0.2], [0.0, 0.0]].iter().enumerate() {
            m[k][7] = w[0];
            m[k][11] = w[1];
        }
        let places: Vec<usize> = m.iter().map(|x| x.as_ptr() as usize).chain([0, 0x160]).collect();
        assert_eq!(unsafe { put_back(LUCIA, &places) }, 2);
        let at = |k: usize| unsafe { read(places[k]) }.unwrap();
        assert_eq!([at(0), at(1), at(2), at(3)], [LUCIA, LUCIA, [-0.2, -0.2], [0.0, 0.0]]);
        let mut w = at(0);
        assert!(!editor(&mut w, -0.058), "nothing left for the editor to do");
    }
}
