# Linux X11 software rendering

The source and license come from the published `gpui-fast-wgpu` 0.1.22 crate. Its upstream archive has SHA-256 `37db284770072dbdf8d1647ba26538f2d79b4bc70597b4122f5400e006306957`.

When two CPU adapters can present to an X11 window, try OpenGL first. Mesa 23.2 on Ubuntu 22.04 can successfully configure its software Vulkan surface while presenting black frames. Hardware selection, explicit device preferences and recovery keep their upstream order. The offline AppImage test reads text from the actual window to catch this regression.
