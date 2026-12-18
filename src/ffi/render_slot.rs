#![forbid(unsafe_code)]

pub(super) enum Restore<T> {
    Ready(bool),
    Closed(T),
    Occupied(T),
}

pub(super) enum PaintResources<R, M> {
    Ready(R, Option<M>),
    RendererBusy,
    ModuleBusy(R),
}

pub(super) fn take_for_paint<R, M>(
    renderer: &mut RenderSlot<R>,
    module: Option<&mut RenderSlot<M>>,
) -> PaintResources<R, M> {
    let Some(renderer) = renderer.take(true) else {
        return PaintResources::RendererBusy;
    };
    match module {
        Some(module) => match module.take(true) {
            Some(module) => PaintResources::Ready(renderer, Some(module)),
            None => PaintResources::ModuleBusy(renderer),
        },
        None => PaintResources::Ready(renderer, None),
    }
}

pub(super) struct RenderSlot<T> {
    value: Option<T>,
    pending: bool,
    closed: bool,
}

impl<T> RenderSlot<T> {
    pub(super) const fn new() -> Self {
        Self {
            value: None,
            pending: false,
            closed: false,
        }
    }

    pub(super) fn take(&mut self, painting: bool) -> Option<T> {
        if let Some(value) = self.value.take() {
            if painting {
                self.pending = false;
            }
            Some(value)
        } else {
            if !self.closed {
                self.pending = true;
            }
            None
        }
    }

    pub(super) fn restore(&mut self, value: T) -> Restore<T> {
        if self.closed {
            return Restore::Closed(value);
        }
        if self.value.is_some() {
            return Restore::Occupied(value);
        }
        self.value = Some(value);
        Restore::Ready(core::mem::take(&mut self.pending))
    }

    pub(super) fn close(&mut self) -> Option<T> {
        self.closed = true;
        self.pending = false;
        self.value.take()
    }

    pub(super) fn get(&self) -> Option<&T> {
        self.value.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::{PaintResources, RenderSlot, Restore, take_for_paint};
    use core::cell::Cell;

    #[test]
    fn reentrant_paint_and_resize_are_deferred_until_the_renderer_returns() {
        let mut slot = RenderSlot::new();
        assert!(matches!(slot.restore(7), Restore::Ready(false)));
        let renderer = slot.take(true).unwrap();
        assert!(slot.get().is_none(), "a borrowed module must not look idle");
        assert!(slot.take(true).is_none());
        assert!(slot.take(false).is_none());
        assert!(matches!(slot.restore(renderer), Restore::Ready(true)));

        let renderer = slot.take(true).unwrap();
        assert!(matches!(slot.restore(renderer), Restore::Ready(false)));
    }

    #[test]
    fn close_during_rendering_defers_release_to_the_renderer_owner() {
        struct Resource<'a>(&'a Cell<bool>);
        impl Drop for Resource<'_> {
            fn drop(&mut self) {
                self.0.set(true);
            }
        }

        let dropped = Cell::new(false);
        let mut slot = RenderSlot::new();
        assert!(matches!(
            slot.restore(Resource(&dropped)),
            Restore::Ready(false)
        ));
        let renderer = slot.take(true).unwrap();
        assert!(slot.close().is_none());
        assert!(!dropped.get());
        match slot.restore(renderer) {
            Restore::Closed(renderer) => drop(renderer),
            _ => panic!("a closed slot must not restore its renderer"),
        }
        assert!(dropped.get());
        assert!(slot.take(true).is_none());
    }

    #[test]
    fn an_occupied_slot_rejects_replacement_without_losing_its_resource() {
        let mut slot = RenderSlot::new();
        assert!(matches!(slot.restore(1), Restore::Ready(false)));
        assert!(matches!(slot.restore(2), Restore::Occupied(2)));
        assert_eq!(slot.take(false), Some(1));
    }

    #[test]
    fn an_early_resize_requests_a_repaint_after_initialization() {
        let mut slot = RenderSlot::new();
        assert!(slot.take(false).is_none());
        assert!(matches!(slot.restore(1), Restore::Ready(true)));
    }

    #[test]
    fn modal_module_borrow_defers_paint_without_clearing_the_frame() {
        let mut renderer = RenderSlot::new();
        let mut module = RenderSlot::new();
        assert!(matches!(renderer.restore(1), Restore::Ready(false)));
        assert!(matches!(module.restore(2), Restore::Ready(false)));

        let borrowed = module.take(false).unwrap();
        let PaintResources::ModuleBusy(held_renderer) =
            take_for_paint(&mut renderer, Some(&mut module))
        else {
            panic!("a busy module must not produce a drawable frame");
        };
        assert!(matches!(
            renderer.restore(held_renderer),
            Restore::Ready(false)
        ));
        assert!(matches!(module.restore(borrowed), Restore::Ready(true)));

        assert!(matches!(
            take_for_paint(&mut renderer, Some(&mut module)),
            PaintResources::Ready(1, Some(2))
        ));
    }

    #[test]
    fn paint_resources_allow_a_placeholder_and_defer_a_busy_renderer() {
        let mut renderer = RenderSlot::new();
        let mut module = RenderSlot::new();
        assert!(matches!(module.restore(2), Restore::Ready(false)));
        assert!(matches!(
            take_for_paint(&mut renderer, Some(&mut module)),
            PaintResources::RendererBusy
        ));
        assert!(matches!(renderer.restore(1), Restore::Ready(true)));
        assert!(matches!(
            take_for_paint(&mut renderer, None::<&mut RenderSlot<i32>>),
            PaintResources::Ready(1, None)
        ));
        assert_eq!(module.take(false), Some(2));
    }
}
