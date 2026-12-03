# Linux X11 software rendering

The source and license come from the published `gpui-fast-wgpu` 0.1.20 crate. Its upstream archive has SHA-256 `4eae5509a5171f8291ebcf4d9821dba934be2b6604b0747ff8b79119f2b410bd`.

When two CPU adapters can present to an X11 window, try OpenGL first. Mesa 23.2 on Ubuntu 22.04 can successfully configure its software Vulkan surface while presenting black frames. Hardware selection, explicit device preferences and recovery keep their upstream order. The offline AppImage test reads text from the actual window to catch this regression.
