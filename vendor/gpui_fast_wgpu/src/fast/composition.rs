// Modified by Longbridge for gpui-fast.
//! Renderers for the extra surfaces of a window that uses window composition
//! (zed-industries/zed#62379).
//!
//! A platform that stacks GPUI overlays as surfaces of their own (Wayland
//! subsurfaces) draws each with a renderer of its own, created here from the
//! window's renderer so the two share a device and a sprite atlas.

use crate::wgpu_renderer::create_surface;
use crate::{WgpuRenderer, WgpuSurfaceConfig};
use raw_window_handle::HasWindowHandle;
use std::rc::Rc;

impl WgpuRenderer {
    /// Creates a renderer for another surface of the same window. It shares
    /// this renderer's device and sprite atlas, so atlas tiles rasterized for
    /// the window are valid on every surface.
    pub fn new_sharing_atlas<W>(
        &self,
        window: &W,
        config: WgpuSurfaceConfig,
    ) -> anyhow::Result<Self>
    where
        W: HasWindowHandle,
    {
        let gpu_context = self
            .context
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("renderer has no shared GPU context"))?;
        let window_handle = window
            .window_handle()
            .map_err(|e| anyhow::anyhow!("Failed to get window handle: {e}"))?;
        let context_ref = gpu_context.borrow();
        let context = context_ref
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("GPU context is not initialized"))?;
        let surface = create_surface(&context.instance, window_handle.as_raw())?;
        context.check_compatible_with_surface(&surface)?;
        let mut renderer = Self::new_internal(
            Some(Rc::clone(gpu_context)),
            context,
            surface,
            config,
            false,
            self.compositor_gpu,
            self.atlas.clone(),
        )?;
        renderer.set_subpixel_layout(self.is_bgr);
        Ok(renderer)
    }

    /// Moves this renderer onto another surface of the same GPU context,
    /// keeping its pipelines and sprite atlas, which are much slower to create
    /// than a surface.
    pub fn replace_surface_sharing_context<W>(
        &mut self,
        window: &W,
        config: WgpuSurfaceConfig,
    ) -> anyhow::Result<()>
    where
        W: HasWindowHandle,
    {
        let gpu_context = Rc::clone(
            self.context
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("renderer has no shared GPU context"))?,
        );
        let context_ref = gpu_context.borrow();
        let context = context_ref
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("GPU context is not initialized"))?;
        self.replace_surface(window, config, &context.instance)
    }
}

/// Falls back to `Fifo` when the surface a renderer moves onto does not
/// support the present mode it was asked for, as [`WgpuRenderer::new`] does
/// for a fresh surface. A reused renderer otherwise asks a new surface for a
/// mode it may not offer (e.g. `Mailbox` on a Wayland popup that only offers
/// `Fifo`), and the next frame panics with "Surface is not configured for
/// presentation" (gpui-kit#4788).
pub(crate) fn clamp_present_mode(renderer: &mut WgpuRenderer, surface: &wgpu::Surface<'static>) {
    let mode = renderer.surface_config.present_mode;
    let supported = {
        let Some(context) = renderer.context.as_ref() else {
            return;
        };
        let Ok(context_ref) = context.try_borrow() else {
            return;
        };
        let Some(context) = context_ref.as_ref() else {
            return;
        };
        surface.get_capabilities(&context.adapter).present_modes
    };
    renderer.surface_config.present_mode = supported_present_mode(Some(mode), &supported);
}

/// Returns `preferred` when the surface supports it, else `Fifo`, which every
/// surface supports.
fn supported_present_mode(
    preferred: Option<wgpu::PresentMode>,
    supported: &[wgpu::PresentMode],
) -> wgpu::PresentMode {
    preferred
        .filter(|mode| supported.contains(mode))
        .unwrap_or(wgpu::PresentMode::Fifo)
}

#[cfg(test)]
mod present_mode_tests {
    use super::supported_present_mode;
    use wgpu::PresentMode;

    #[test]
    fn falls_back_to_fifo_when_preferred_mode_is_unsupported() {
        // A Wayland popup surface on Mesa/AMD that only offers Fifo (gpui-kit#4788).
        assert_eq!(
            supported_present_mode(Some(PresentMode::Mailbox), &[PresentMode::Fifo]),
            PresentMode::Fifo
        );
        assert_eq!(
            supported_present_mode(None, &[PresentMode::Mailbox]),
            PresentMode::Fifo
        );
    }

    #[test]
    fn keeps_preferred_mode_when_supported() {
        assert_eq!(
            supported_present_mode(
                Some(PresentMode::Mailbox),
                &[PresentMode::Fifo, PresentMode::Mailbox]
            ),
            PresentMode::Mailbox
        );
    }
}
