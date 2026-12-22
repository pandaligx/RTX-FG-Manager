// Modified by Longbridge for gpui-fast.
//! The device limits GPUI asks of an adapter.
//!
//! `WgpuContext::create_device` starts from `Limits::downlevel_defaults()` on
//! every adapter that has storage buffers in the vertex and fragment stages.
//! Those defaults also ask for compute shaders and storage textures, which the
//! renderer never uses. An OpenGL 4.1 adapter with `GL_ARB_shader_storage_buffer_object`
//! has the storage buffers but neither of the others: Mesa's d3d12 driver
//! (WSLg, the GPU of a Windows host) reports 0 for every compute and
//! storage texture limit. `request_device` then fails with "Limit
//! 'max_compute_workgroups_per_dimension' value 65535 is better than allowed
//! 0", and adapter selection falls through to a software renderer
//! (lavapipe or llvmpipe), drawing every frame on the CPU.

/// `required` with the limits GPUI doesn't use (compute shaders, storage
/// textures) lowered to what `adapter` offers. The limits GPUI does use are
/// left as they are, so an adapter that lacks those still fails
/// `request_device`. An adapter that already met every limit gets `required`
/// unchanged.
pub(crate) fn clamp_unused_limits(
    mut required: wgpu::Limits,
    adapter: &wgpu::Limits,
) -> wgpu::Limits {
    macro_rules! at_most_adapter {
        ($($field:ident),* $(,)?) => {
            $(required.$field = required.$field.min(adapter.$field);)*
        };
    }
    at_most_adapter!(
        max_storage_textures_per_shader_stage,
        max_storage_textures_in_vertex_stage,
        max_storage_textures_in_fragment_stage,
        max_compute_workgroup_storage_size,
        max_compute_invocations_per_workgroup,
        max_compute_workgroup_size_x,
        max_compute_workgroup_size_y,
        max_compute_workgroup_size_z,
        max_compute_workgroups_per_dimension,
    );
    required
}

#[cfg(test)]
mod tests {
    use super::clamp_unused_limits;

    /// The limits Mesa's d3d12 driver reports through wgpu's GL backend on
    /// WSLg (OpenGL 4.1, storage buffers, no compute, no image load/store).
    fn gl_4_1_without_compute() -> wgpu::Limits {
        wgpu::Limits {
            max_storage_buffers_per_shader_stage: 8,
            max_storage_buffer_binding_size: 128 << 20,
            max_storage_textures_per_shader_stage: 0,
            max_storage_textures_in_vertex_stage: 0,
            max_storage_textures_in_fragment_stage: 0,
            max_compute_workgroup_storage_size: 0,
            max_compute_invocations_per_workgroup: 0,
            max_compute_workgroup_size_x: 0,
            max_compute_workgroup_size_y: 0,
            max_compute_workgroup_size_z: 0,
            max_compute_workgroups_per_dimension: 0,
            ..wgpu::Limits::downlevel_defaults()
        }
    }

    fn failing_limits(required: &wgpu::Limits, adapter: &wgpu::Limits) -> Vec<&'static str> {
        let mut failing = Vec::new();
        required.check_limits_with_fail_fn(adapter, false, |name, _, _| failing.push(name));
        failing
    }

    #[test]
    fn a_gl_adapter_without_compute_meets_the_clamped_limits() {
        let adapter = gl_4_1_without_compute();
        let required = wgpu::Limits::downlevel_defaults()
            .using_resolution(adapter.clone())
            .using_alignment(adapter.clone());
        assert!(
            !failing_limits(&required, &adapter).is_empty(),
            "downlevel_defaults() alone asks for compute"
        );
        let clamped = clamp_unused_limits(required, &adapter);
        assert_eq!(failing_limits(&clamped, &adapter), Vec::<&str>::new());
    }

    #[test]
    fn an_adapter_that_met_every_limit_gets_them_unchanged() {
        let adapter = wgpu::Limits::default();
        let required = wgpu::Limits::downlevel_defaults();
        assert_eq!(clamp_unused_limits(required.clone(), &adapter), required);
    }

    #[test]
    fn the_limits_gpui_uses_are_not_lowered() {
        let adapter = wgpu::Limits {
            max_storage_buffers_per_shader_stage: 0,
            ..gl_4_1_without_compute()
        };
        let clamped = clamp_unused_limits(wgpu::Limits::downlevel_defaults(), &adapter);
        assert_eq!(
            failing_limits(&clamped, &adapter),
            vec!["max_storage_buffers_per_shader_stage"]
        );
    }
}
