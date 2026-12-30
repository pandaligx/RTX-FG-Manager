# Linux X11 software rendering

The source and license come from the published `gpui-fast-wgpu` 0.1.25 crate. Its upstream archive has SHA-256 `036b7d51df29b6e61e51d9bc15ddf6bbbad5554f360170c100fc4acc31782c79`.

When two CPU adapters can present to an X11 window, try OpenGL first. Mesa 23.2 on Ubuntu 22.04 can successfully configure its software Vulkan surface while presenting black frames. Hardware selection, explicit device preferences and recovery keep their upstream order. The offline AppImage test reads text from the actual window to catch this regression.
