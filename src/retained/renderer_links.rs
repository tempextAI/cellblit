//! The hyperlink pool of [`CliRenderer`].
//!
//! A retained app that owns only a [`CliRenderer`] reaches the pool the
//! primitive renderer reads when it emits OSC 8 hyperlinks, so link IDs it
//! allocates there are presented by the existing diff loop.

use std::cell::RefCell;

use super::CliRenderer;
use crate::link::{LinkPolicy, LinkPool};
use crate::renderer::Renderer;

/// Identity and registration rules for IDs stored in a paint cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::retained) struct PaintLinkKey {
    cell_id_revision: u64,
    policy: LinkPolicy,
    max_links: Option<usize>,
}

impl PaintLinkKey {
    pub(super) fn new(pool: &mut LinkPool) -> Self {
        Self {
            cell_id_revision: pool.cell_id_revision(),
            policy: pool.policy().clone(),
            max_links: pool.max_links(),
        }
    }
}

thread_local! {
    static ACTIVE_LINKS: RefCell<Option<(PaintLinkKey, LinkPool)>> = const { RefCell::new(None) };
}

/// Bind only the paint operation, not application callbacks or presentation.
/// Nested paint restores the previous scope, including on unwind.
pub(super) fn with_paint_links<T>(pool: &mut LinkPool, draw: impl FnOnce() -> T) -> T {
    struct Scope<'a> {
        pool: &'a mut LinkPool,
        previous: Option<(PaintLinkKey, LinkPool)>,
    }
    impl Drop for Scope<'_> {
        fn drop(&mut self) {
            let active = ACTIVE_LINKS.with(|slot| slot.replace(self.previous.take()));
            if let Some((_, pool)) = active {
                *self.pool = pool;
            }
        }
    }
    let key = PaintLinkKey::new(pool);
    let previous = ACTIVE_LINKS.with(|slot| slot.replace(Some((key, std::mem::take(pool)))));
    let _scope = Scope { pool, previous };
    draw()
}

pub(super) fn with_primitive_paint_links<T>(
    renderer: &mut Renderer,
    draw: impl FnOnce(&mut Renderer) -> T,
) -> T {
    struct Restore<'a> {
        renderer: &'a mut Renderer,
        pool: LinkPool,
    }
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            *self.renderer.link_pool() = std::mem::take(&mut self.pool);
        }
    }
    let pool = std::mem::take(renderer.link_pool());
    let mut restore = Restore { renderer, pool };
    with_paint_links(&mut restore.pool, || draw(restore.renderer))
}

pub(in crate::retained) fn paint_link_key() -> Option<PaintLinkKey> {
    ACTIVE_LINKS.with(|slot| {
        let active = slot.borrow();
        let (key, _) = active.as_ref()?;
        key.policy.is_enabled().then(|| key.clone())
    })
}

pub(in crate::retained) fn with_active_link_pool<T>(
    draw: impl FnOnce(Option<&mut LinkPool>) -> T,
) -> T {
    struct Restore(Option<(PaintLinkKey, LinkPool)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ACTIVE_LINKS.with(|slot| slot.replace(self.0.take()));
        }
    }
    // A hook may draw another tree. Do not expose or keep a TLS borrow of
    // this pool while application code runs.
    let mut active = Restore(ACTIVE_LINKS.with(RefCell::take));
    draw(
        active
            .0
            .as_mut()
            .and_then(|(key, pool)| key.policy.is_enabled().then_some(pool)),
    )
}

impl CliRenderer {
    /// Return the hyperlink pool the terminal-backed renderer presents from,
    /// the one [`Renderer::link_pool`] returns.
    ///
    /// A headless renderer has no primitive renderer, so this returns `None`.
    /// Headless frame exports use their own internal pool.
    pub fn link_pool(&mut self) -> Option<&mut LinkPool> {
        self.primitive.as_mut().map(Renderer::link_pool)
    }
}

#[cfg(test)]
mod tests {
    use crate::retained::CliRenderer;
    use crate::terminal::Capabilities;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn headless_renderer_has_no_link_pool() -> TestResult {
        let mut renderer = CliRenderer::new(10, 2);
        assert!(
            renderer.link_pool().is_none(),
            "a fresh headless renderer has no presenting pool"
        );

        renderer.set_headless_capabilities(Capabilities {
            hyperlinks: true,
            ..Capabilities::default()
        });
        let before = renderer.render_frame_headless().clone();
        assert!(
            renderer.capabilities().hyperlinks,
            "a headless renderer reads its headless capabilities"
        );
        assert!(
            renderer.link_pool().is_none(),
            "a headless frame with hyperlink capability still has no pool"
        );

        let after = renderer.render_frame_headless();
        assert_eq!(
            (after.width(), after.height()),
            (before.width(), before.height())
        );
        let first = after.get(0, 0).ok_or("missing cell")?;
        assert_eq!(Some(first), before.get(0, 0));
        assert_eq!(after.cells(), before.cells());
        Ok(())
    }
}
