//! Smooth scroll-into-view for the instance sub-rows of the Boss ability panel, inside the
//! left sidebar's scroll area.
//!
//! GPUI offers no "scroll this element into view" call, so a row paints a zero-cost probe
//! that knows the row's bounds; when the row is the pending request, the probe works out the
//! minimal distance that makes it fully visible (nothing when it already is) and eases the
//! sidebar's [`ScrollHandle`] there over the following frames (ease-in-out, a duration
//! growing with the square root of the distance).

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{canvas, point, prelude::*, px, IntoElement, Pixels, ScrollHandle};

/// A running smooth scroll of the sidebar towards the row `id`.
struct Anim {
    id: String,
    from: Pixels,
    to: Pixels,
    start: Instant,
    duration: Duration,
    /// The offset this animation set last; anything else means the user scrolled.
    last: Pixels,
}

#[derive(Default)]
pub struct SidebarScroll {
    handle: RefCell<Option<ScrollHandle>>,
    pending: RefCell<Option<String>>,
    anim: RefCell<Option<Anim>>,
}

impl SidebarScroll {
    /// The sidebar's scroll handle (set by the editor layout).
    pub fn set_handle(&self, handle: ScrollHandle) {
        *self.handle.borrow_mut() = Some(handle);
    }

    /// Scroll the row of the boss instance `id` into view on the next frame it is painted.
    pub fn request(&self, id: &str) {
        *self.pending.borrow_mut() = Some(id.to_string());
    }

    /// Add as an absolute `size_full` child of the row element.
    pub fn row_probe(self: &Rc<Self>, id: String) -> impl IntoElement {
        let this = self.clone();
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let Some(handle) = this.handle.borrow().clone() else {
                    this.pending.borrow_mut().take();
                    return;
                };
                if this.pending.borrow().as_deref() == Some(id.as_str()) {
                    this.pending.borrow_mut().take();
                    let viewport = handle.bounds();
                    let offset = handle.offset();
                    let delta = if bounds.top() < viewport.top() {
                        viewport.top() - bounds.top()
                    } else if bounds.bottom() > viewport.bottom() {
                        -(bounds.bottom() - viewport.bottom())
                    } else {
                        px(0.)
                    };
                    let max = handle.max_offset().y;
                    let to = (offset.y + delta).max(-max).min(px(0.));
                    let distance = f32::from(to - offset.y).abs();
                    *this.anim.borrow_mut() = (distance >= 0.5).then(|| Anim {
                        id: id.clone(),
                        from: offset.y,
                        to,
                        start: Instant::now(),
                        last: offset.y,
                        duration: Duration::from_secs_f32(
                            (distance.sqrt() / 60.0).clamp(0.1, 0.75),
                        ),
                    });
                }
                let mut slot = this.anim.borrow_mut();
                let Some(running) = slot.as_mut().filter(|a| a.id == id) else {
                    return;
                };
                // A wheel or scrollbar drag during the animation takes over.
                if (handle.offset().y - running.last).abs() > px(1.) {
                    *slot = None;
                    return;
                }
                let t = (running.start.elapsed().as_secs_f32() / running.duration.as_secs_f32())
                    .clamp(0.0, 1.0);
                let eased = t * t * (3.0 - 2.0 * t);
                let y = running.from + (running.to - running.from) * eased;
                let x = handle.offset().x;
                handle.set_offset(point(x, y));
                running.last = y;
                if t >= 1.0 {
                    *slot = None;
                }
                window.request_animation_frame();
            },
        )
        .absolute()
        .size_full()
    }
}
