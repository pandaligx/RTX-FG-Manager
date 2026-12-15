# Linux X11 software rendering

The source and license come from the published `gpui-fast-wgpu` 0.1.23 crate. Its upstream archive has SHA-256 `e885157c304d7c41a92b4f3e48bb7c178645e14b0c1025ca37a27414957eb96e`.

When two CPU adapters can present to an X11 window, try OpenGL first. Mesa 23.2 on Ubuntu 22.04 can successfully configure its software Vulkan surface while presenting black frames. Hardware selection, explicit device preferences and recovery keep their upstream order. The offline AppImage test reads text from the actual window to catch this regression.
