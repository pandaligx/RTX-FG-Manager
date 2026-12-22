# Linux X11 software rendering

The source and license come from the published `gpui-fast-wgpu` 0.1.24 crate. Its upstream archive has SHA-256 `7df1e27a9689cb0d26b5107473baacd1210dae6ef12913b98f5f253a683731e9`.

When two CPU adapters can present to an X11 window, try OpenGL first. Mesa 23.2 on Ubuntu 22.04 can successfully configure its software Vulkan surface while presenting black frames. Hardware selection, explicit device preferences and recovery keep their upstream order. The offline AppImage test reads text from the actual window to catch this regression.
