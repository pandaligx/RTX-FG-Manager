# Changelog

## 4.3.67 — 2026-12-30

- RTX Encore 2.8.0 adds MWSR Quality, SGSR (SDR only), motion estimation resolution and DLSS-G quick warm-up. Experimental Smooth Motion low latency is off by default. Upgrades preserve existing image settings.
- OptiScaler NR 0.10.19 updates the Simplified Chinese menu and optional SR/RR pack. RTX 20 and 30 series users can choose internal multi-frame generation. Restart the game after switching. External mode remains the default, with separate controls for the output multiplier and limit.
- Share the new settings in player presets. The manager checks compatibility when switching versions, prevents stale presets after changing games and preserves user files when resuming a Streamline installation.
- Updated GPUI Kit to 1.2.0 and GPUI Fast to 0.1.25. Fixed occasional redraw issues when reopening windows and improved stability on exit.

## 4.3.66 — 2026-12-27

- Fixed an issue in Silver Palace with the original Dlssg 0.4.3-bugfix2. Comments after section headers could prevent XeSS frame generation presets from applying or create duplicate sections. Reapply the XeSS preset if affected. Switching back to DLSS or uninstalling restores the original configuration.
- Coloring shared preset notes now preserves headings, lists and quotes, even when you select a whole line. You can color text within a table cell. Clearing a color keeps the original formatting.

## 4.3.65 — 2026-12-27

- MFG Unlocker 1.8.2 adds controls for custom DLSS render scale, dynamic resolution limits and native quality. In plugin mode, press Insert to open the bundled OptiScaler menu in English or Simplified Chinese.
- On compatible RTX systems running DX11 or DX12 games, the bundled MFG 1.8.x plugin setup now adds only missing DLSS Super Resolution and Streamline components. It preserves game files and no longer needs an extra frame generation checkbox or a separate folder.
- Shared setups can include the new settings saved in game. Older setups still default to the author's patch version and keep your own menu language and shortcuts.
- Highlight text in player notes to choose from six colors, clear the color or undo a change.
- The library now has row numbers and a draggable scrollbar that widens while scrolling and narrows at the edge when idle. Select the search icon to start typing and press Esc to collapse the field. Thanks for the feedback in GitHub #29.

## 4.3.64 — 2026-12-26

- MFG Unlocker 1.7.3, 1.8.0 and 1.8.1 now offer English and Simplified Chinese menus in plugin mode. Press Insert to open the menu and select your language. The initial language follows your region.
- In plugin mode, 1.8.0 and 1.8.1 can add components for compatible games without native frame generation. This option is off by default and preserves native components.
- Save your frame generation engine, multiplier and target frame rate in the game, then exit before sharing. Players can apply your settings, loader and required components in one click while keeping their own language and hotkeys.
- Fixed a runtime mismatch during reinstallation and sharing. Uninstalling preserves files you added manually.
- Genshin Impact can now use multi frame generation on compatible setups. Once 小南瓜 publishes the setup, open player recommendations, select it, check your game version and choose Install and Apply. Follow the game rules. Results depend on hardware and game version.

## 4.3.63 — 2026-12-26

- MFG Unlock (RenoDX) now defaults to 2.1.1 on 64-bit games. Version 2.0.0 remains available. New controls cover frame interpolation, depth and motion estimation, and subpixel jitter.
- Experimental support for 32-bit DX9 and DX11 games installs the matching DXVK files and a separate helper. Requires Vulkan and excludes games with anti-cheat.
- Fixed the DLL and Streamline pairing for Marvel’s Spider-Man: Miles Morales. Choose d3d12.dll. Uninstall now distinguishes patch files from game originals more reliably.
- Fixed inconsistent GPU names after an interrupted restore. Recovery is offered only when the original model can be verified.
- Shared setups are filtered for client compatibility before counting, sorting and paging. Version 4.3.62 can still use 2.0.0 setups.

### What has changed since 4.3.6?

- **Choose a version.** Pick a scheme, then a version. Your choice is saved per game. New options include ANR, OptiScaler with a Simplified Chinese menu and MFG Unlock (RenoDX). Older Pumpkin builds remain available.
- **Install another player’s setup.** Version 4.3.6 already offered sharing and voting. Now you can browse cloud rankings by game, compare changed settings and keep the author’s version. Check preset and runtime compatibility before switching versions, then choose which parts to install.
- **Manage runtimes.** The DLSS / XeSS window compares installed and target versions and lets you back up originals. Uninstall uses the installation record to restore components shared by multiple game directories.
- **Find games.** Improved localized titles for non-Steam games, executable detection and scanning of large folders. Thanks to [@PuerJJJ](https://github.com/PuerJJJ) for the scanning improvements in [#27](https://github.com/pandaligx/RTX-FG-Manager/pull/27).
- **Download and update.** Built-in downloads support resume and retry. From 4.3.6 on Windows, update to 4.3.21 first and check again. The Linux x86_64 AppImage manages Windows games under Wine or Proton.

## 4.3.62 — 2026-12-25

- Added MFG Unlock (RenoDX) 2.0.0 Standalone. Choose one DLL entry, adjust presets, install matching runtimes, share setups and restore original files on uninstall. MFG Unlocker remains a separate option.
- The patch version selector now sits just above Install & Apply in setup details. It defaults to the version shared by the author.
- Improved detection of newly installed games. If a game renames a patch DLL, the uninstaller checks the installation record and file contents before removing a matching copy.
- The manager warns when it detects anti-cheat software. Online games may restrict third-party patches. Check the game’s rules before use.

## 4.3.61 — 2026-12-23

- Shared setups open with the author's patch version selected. Choose another version of the same project to see which presets or runtimes need changes before installing.
- Added MFG Unlocker 1.8.1 and its matching OptiScaler build. Version 1.8.0 remains available. Plugin mode checks existing files, and Vulkan games keep their in-game upscaling settings.
- Fixed cases where files left behind by ANR blocked OptiScaler NR installation. Other plugins and custom settings are preserved.
- Fixed startup with redirected Windows user folders. On Linux, the AppImage now restarts correctly after a reset and retains the Wine prefix.

## 4.3.60 — 2026-12-22

- Choose a project and a version separately. Each game remembers its selection. The Little Pumpkin profile is back with 0.4.3 R1, 0.4.2 R3, 0.4.1 R2 and 0.3.5.
- MFG Unlocker 1.8.0 can install its matching OptiScaler build in plugin mode. Choose the DLL name and let the manager add the files your game needs. Uninstall preserves existing settings and other plugins.
- OptiScaler 0.10.17 includes a Simplified Chinese menu. The Super Resolution and Ray Reconstruction acceleration pack is optional. Shared presets support new settings and earlier versions.
- MFG releases share one layout, with multiple DLL selection retained for older releases. The support dialog follows the app theme and opens and closes more smoothly.

## 4.3.59 — 2026-12-20

- In Silver Palace, stock Dlssg 0.4.3-bugfix2 now updates the game settings for XeSS frame generation. If you used native XeSS or FSR, reapply your preset. Switching back to DLSS or uninstalling restores the original settings.
- OptiScaler 0.10.16 adds per-pass image settings for the second and third neural rendering passes and can reuse work from the first pass on supported setups. The in-game menu is in Simplified Chinese.
- Pipo 0.4.5 (sm86-11) uses one of six DLL entries at a time. The default is version.dll. Existing multi-entry installations can still be upgraded or removed.
- A new Support the author button sits next to the theme picker. The app is free and tips are optional.

## 4.3.58 — 2026-12-16

- Stay signed in when the recommendations service has a temporary connection problem.
- Downloads try another mirror when the first asks for a long wait. Files are still verified after download.
- Fixed upside-down game icons and slow scans caused by malformed icons.
- Updated network and data parsing components for better stability.

## 4.3.57 — 2026-12-15

- The Cloud builds page now uses simpler icons and shows the last refresh time at the bottom right. Search for more games by their original title or executable name.
- The first three builds in the selected order have gold, silver and bronze borders. Badges highlight likes and installs.
- Linked platforms appear in the account menu. When linking for the first time, you can review and import profile links from your public builds.
- Improved sign-in queues and leaderboard loading. Retries no longer use another install reporting slot. A new installation still counts separately.

## 4.3.56 — 2026-12-15

- Explore popular games and contributors by install count in Cloud builds. Open a game to compare top builds, patches and GPU families.
- Updates can download in the background. Review the changes and restart when ready.
- OptiScaler 0.10.11 adds saved Neural Rendering presets and DX12 calibration. Optional SR/RR acceleration is available for RTX 20/30 GPUs on Windows.
- GPUI Kit 1.0 and GPUI Fast 0.1.23 improve initial window rendering and keyboard navigation.

## 4.3.55 — 2026-12-13

- Game library scans use less memory and run faster in folders with many textures, audio files or other assets. Thanks to [@PuerJJJ](https://github.com/PuerJJJ) for the optimization and regression test in [PR #27](https://github.com/pandaligx/RTX-FG-Manager/pull/27).
- Shared plans load the next page as you scroll. Add a subtitle and preview your card and formatted notes while editing. The CPU model is filled in automatically. In plan details, you can expand or collapse the notes.
- Use the profile icon at the bottom left to manage your account. Your nickname, avatar and linked Bilibili, Douyin and HeyBox profiles follow you across devices.
- Click the GPU icon next to a plan to see supported models by feature. Six P102, P104 and P106 models are now available when renaming a GPU.
- On Windows, a name backup for a disconnected GPU no longer blocks a reset after moving to a different PC or replacing the card. The backup stays available for the original GPU.

## 4.3.54 — 2026-12-12

- Improved Chinese title matching for non-Steam games with 1,779 additional entries. Standalone games such as Azur Promilia and Silver Palace can now be identified from local installation details. Custom names still take priority.
- Moved Select all and Search to the left of the library toolbar. Click the magnifying glass to open the floating search field at the bottom. Press Esc to close it. Select all affects only the filtered results.
- Fixed a startup error that could occur before the Silver Palace main menu with XeSS frame generation and the original Dlssg_for_sm86 0.4.3-bugfix2. Applying a local or shared XeSS preset backs up Engine.ini and makes the adjusted file read-only. Switching back to DLSS, disabling frame generation in the patch or uninstalling the patch restores the file.
- Added a gamepad icon for the library and matched window title bars to their content backgrounds. Shared plans no longer repeat the English game title above the list.

## 4.3.53 — 2026-12-12

- Updated RTX Encore to 2.7.0. On RTX 30 GPUs, choose Ray Reconstruction preset F under Preset settings → Image quality to adjust the performance option. A compatible runtime is required. Restart the game after changing the switch.
- Frame generation preset C now supports Refined artifact protection. Some DX12 games can combine Ray Reconstruction with Pre-SR Neural Rendering.
- Fixed preset F getting lost during import. Upgrades and shared presets preserve your performance setting.
- Fixed background refreshes occasionally interrupting cleanup confirmation. Added stricter checks for configuration file sizes and patch download addresses.

## 4.3.52 — 2026-12-11

- New installations of MFGUnlocker.asi with OptiScaler include the matching Streamline 2.14.16 files. The in-game menu shows the active frame generation mode in Simplified Chinese or English. On an RTX 4060 Ti, Stormgate reached 4X in a DX12 AI match and retained 2X after a reinstall and game restart.
- Fixed MFG plugin removal leaving behind a manager-created `OptiScaler.ini` and a subsequent install incorrectly reporting a missing OptiScaler 10 host. Existing settings and other plugins are preserved.
- MFG Unlocker 1.7.3 can install a new OptiScaler host under a chosen filename or add just the ASI to an existing host. The MFG menu language can be set at installation and initially defaults to Simplified Chinese or English according to the system region.

## 4.3.51 — 2026-12-11

- Updated RTX Encore to 2.5.3. Its default settings match 2.5.2.
- Updated OptiScaler-NR to 0.10.10 with signed Dlssg_for_sm86 0.4.3-bugfix2 components. Press Insert for the Simplified Chinese menu, including frame-generation kernel selection, neural-rendering controls and dynamic multi-frame generation. New presets can be shared, and older clients preserve them when editing notes.
- MFG-Unlocker 1.7.3 plugin mode can install the matching OptiScaler nightly in a clean game directory. Standalone DLL installation remains available. Removing the plugin preserves existing host settings and earlier logs.
- Updated to GPUI Kit 0.13.0 and GPUI Fast 0.1.22. Settings, runtimes and player recommendations use the new asynchronous window API.

## 4.3.50 — 2026-12-08

- Updated stock Dlssg_for_sm86 to 0.4.3-bugfix2. This fixes XeSS frame generation failures on some Windows 10 systems and black screens in some games using OptiScaler.
- Upgrading from stock 0.4.3 preserves your presets. Uninstalling removes the shader compilation cache created by the patch for that game.

## 4.3.49 — 2026-12-04

- Updated stock Dlssg_for_sm86 and the Delta Force DX12/Vulkan scheme to 0.4.3. The default is DLSS 4X, with up to 6X for DLSS and 4X for XeSS. Super Resolution and Ray Reconstruction start off and can be enabled in presets.
- MFG Unlocker 1.7.3 fixes XeMFG getting stuck at 2X in some games.
- OptiScaler 0.10.0 retains the Simplified Chinese menu and adopts the new Wine / Proton defaults.

## 4.3.48 — 2026-12-03

- RTX Encore 2.5.2 recognizes NVIDIA driver 621.47 for Smooth Motion and fixes Neural Rendering in No Man's Sky when using Vulkan with ReShade 6.8.
- OptiScaler 0.9.98 keeps the Simplified Chinese menu. It warns when hardware-accelerated GPU scheduling prevents DLSS frame generation and can free VRAM under memory pressure after Neural Rendering is turned off. The upstream release also fixes DLSS frame generation in some RTX 20/30 games under Proton.
- If the connection drops briefly while you share a new setup, the manager can retry the same submission without creating a duplicate.
- Updated the interface to GPUI Kit 0.12.0 and GPUI Fast 0.1.20. The Windows build now checks the startup manifest required by the new framework.

## 4.3.47 — 2026-11-28

- Added OptiScaler-NR-PreSR-MFG 0.9.97 with a Simplified Chinese in-game menu. The manager installs the private Streamline 2.14.16 plugins automatically. Press `Insert` and choose **Save Settings** to keep changes after restarting the game. DLSS Neural Rendering 310.9.16 is optional and off by default.
- When selected, the Neural Rendering runtime is installed beside the game executable. If the game already has an identical file, the manager reuses it and keeps it on uninstall.
- Shared RTX Encore setups install the runtimes the author selected, including frame generation components for games that ship without them. Choose the patch alone to skip optional runtimes.
- Opening player setups for a manually added game such as AzurPromilia now shows its matching public setups immediately.

## 4.3.46 — 2026-11-27

- Where Winds Meet now gets the Neural Rendering kit configuration for its edition on Windows. To repair a previous global installation, exit the game and reinstall with the kit selected. Your graphics settings are preserved.
- When sharing or editing a setup, the optional author, profile and video fields now appear above the patch details.

### Acknowledgments

- Thanks to ISHOW操作 on HeyBox and Tamako on Douyin for supporting the project. Both profiles are available in Settings → About.

## 4.3.45 — 2026-11-27

- Shared setups show successful installs and can be sorted by likes, last update or downloads. Retrying the same install counts once.
- Email sign-in supports domain suggestions and pasting a six-digit code. The setup count and sort menu are now at the left of the toolbar, and About groups the author's links into one row of icons.
- On Windows, the international edition of Where Winds Meet (wwm.exe) can use the same optional Neural Rendering kit as the Chinese edition.

## 4.3.44 — 2026-11-26

- An optional DLSS Neural Rendering kit is available for Where Winds Meet on Windows. Select yysls.exe, choose stock 0.4.2 or Delta R3, and select version.dll as the only entry. The kit is available in the install dialog.
- Players can now include the kit in a shared setup. Installation checks the game's plugins and file conflicts, and uninstalling restores the original files.

## 4.3.43 — 2026-11-25

- The runtime window now recognizes native DLSS Neural Rendering components in games such as Where Winds Meet. Updating or restoring Streamline preserves the game's Neural Rendering and Late Warp plugins.
- Both ends of the player setups button's light sweep now taper, with a narrower inner glow. Each cycle takes four seconds.
- Screen readers can now announce whether the sidebar and advanced preset controls are expanded or collapsed. The UI build is pinned to the official GPUI Kit 0.11.0 release commit.

## 4.3.42 — 2026-11-23

- Add an optional display name when sharing a setup. It appears beside the avatar, and profile link tooltips now name the platform.
- The player setups button has a four-second color sweep that glows inward. Fixed a flickering line beside the animated people icon.
- Filled in missing interface translations and updated the desktop UI to GPUI Kit 0.11.0 and GPUI Fast 0.1.19.

## 4.3.41 — 2026-11-23

- Updated MFG-Unlocker to 1.7.2. Supported games can use their DLSS Frame Generation switch for fixed-multiplier XeMFG. Uninstalling restores the original host when the manager updated an existing OptiScaler installation.
- For the Steam edition of Marvel’s Spider-Man: Miles Morales with the Delta R3 patch, applying a multiplier also updates the game’s NVIDIA profile. Selecting the default multiplier or uninstalling restores the original setting. DLSS supports up to 6X and XeSS up to 4X.
- Players can add Douyin, Bilibili and HeyBox profiles beside a setup’s share date. When a setup includes a video tutorial, a play button beside the details button opens it from the card. Paste the full message copied from a mobile app, including Douyin and Bilibili short links. The runtime list shows only files that need installing or updating.
- Fixed two cleanup and catalog issues that could remove an existing OptiScaler host or bring back a withdrawn scheme after a refresh.

## 4.3.40 — 2026-11-21

- In Miles Morales on Steam, the Delta patch reads its multiplier from `dlssg_sm86.ini`. Select DLSS Frame Generation and native Streamline plugins for 4X or 6X DLSS. The manager backs up the original Streamline entry point and restores it on uninstall. DLSS defaults to 4X. XeSS supports up to 4X.
- The standard and Delta editions of Dlssg_for_sm86 0.4.2 can update a game’s existing DLSS Super Resolution, Ray Reconstruction, Frame Generation and native Streamline plugins independently. All four updates are opt-in and can be restored.
- Fixed missing or blurry Steam game icons and detection of the Miles Morales crash reporter as the game. Dlssg_for_sm86-MFG-version uses its project name and supports selecting multiple entry DLLs.
- Player setups can include native Streamline versions and multiple entry DLLs. Vote counts appear below their icons, and the runtime window uses less space.

## 4.3.39 — 2026-11-20

- Open a game’s player recommendations to see setups shared under its verified storefront entries in one list. Each setup keeps its original platform. This also fixes missing setups for Arknights: Endfield.
- On Windows, the library can recognize NetEase official-client installations from their installation records. NetEase Games is also available when sharing a setup.
- Recommendation cards separate the title and date from details and voting. The detail view and email sign-in controls now follow the manager’s font size and use less space.
- The DLSS / XeSS window shows the installed and target versions together. Expand **View files** to see multiple locations or native Streamline plugins. The folder button opens the exact plugin directory.

## 4.3.38 — 2026-11-20

- Fixed ANR FG leaving `anr-vkloader.dll` in the game folder after uninstall. The leftover file could block reinstallation even when the game library showed the patch as uninstalled.
- The game library now identifies leftover ANR runtimes. Close the game and reinstall ANR directly, or select **Clean residuals**. Cleanup preserves the game's own Vulkan loader and other OptiScaler plugins.

## 4.3.37 — 2026-11-20

- Replace the Pipo Vulkan entry with sm86-10 for DX12. The new build defaults to preset C and kernel mode 2. Existing Vulkan installations can still be uninstalled and restored.
- Add Encore 2.5.0 MWSR spatial upscaling, its sharpening and AA controls, and Korean menu selection. Update ANR FG to B20 with scRGB HDR and Blackwell model packs.
- Update GPUI Kit to 0.10.0 and GPUI Fast to 0.1.16. Partial library selections show a mixed checkbox. Animation settings use the platform preference when requested.
- Link a platform game to shares saved under an older executable name after confirmation. New shares use the platform entry. Default titles show the GPU and tested patch version. Fixed a crash when confirming a game link.
- Compare the game's runtime versions with the patch's bundled versions before installation. The preview follows the selected components and shows what will happen in each managed directory.

## 4.3.36 — 2026-11-15

- Fix uninstalling games with multiple deployment directories that share DLSS/Streamline files. Keep shared files until the last managed directory is removed, then restore the verified original; recover legacy duplicate backups without overwriting external changes.
- Complete matching Encore component selections as one batch to avoid repeatedly backing up the same shared runtime.
- Select Phantom Blade Zero's `platform/steam/PBZ.exe` renderer. Repair saved library entries and keep older launcher deployments reachable for cleanup only.
- 修复多目录游戏共用 DLSS/Streamline 时卸载误报文件被修改的问题；兼容旧版重复备份，最后一处卸载后还原原件。
- 影之刃零使用 `platform/steam/PBZ.exe`，自动修正旧游戏库记录，旧错误目录仅保留清理入口。其他补丁、界面和更新通道不变。

## 4.3.35 — 2026-11-14

- Update ANR FG to V.B16 with new frame-generation model weights. Preserve B15 settings and shared presets, and show upstream beta labels in recommendation cards.
- Upgrade the custom Delta Force / Vulkan scheme from Dlssg_for_sm86 0.4.1 to 0.4.2, retaining private Streamline 2.14.16, DLSS up to 6X and the 4X default. Keep legacy custom 0.3.5 and other schemes.
- Preserve settings and shared presets during upgrades; uninstall/reinstall uses 0.4.2 defaults. XeSS `UseHudless=Auto` in 0.4.2 also interpolates the UI.
- Add the ANR FG Insert (Ins) menu hint and clear NVIDIA / AMD / Intel support information.
- Show GitHub and GPU-support icons in the scheme picker. Simplify detection text and identify detected Easy Anti-Cheat, BattlEye and ACE components.
- Align scheme icons, shorten sidebar hints and use a continuous four-second recommendation glow. Refresh game names, show catalog dates and sync status, and retry failed automatic checks after one hour.
- Refresh English/Chinese screenshots and Windows/Linux download buttons. Keep existing update channels and combined download statistics.

## 4.3.34 — 2026-11-14

- Update standard Dlssg_for_sm86 to 0.4.2 with its complete loader and component bundle. Fresh installations use the upstream INI, including `Optimized=1`; upgrades preserve edits and uninstall/reinstall restores defaults.
- Clarify that XeSS `UseHudless=Auto` in 0.4.2 no longer requires a HUD-less input and also interpolates the UI. Keep custom Delta Force 0.4.1 6X and legacy custom 0.3.5 unchanged.
- Add the ANR FG V.B15 full package, including its paired OptiScaler host, models and runtime files, with one loader, frame multiplier cap, scene-cut protection, compute-path settings and preset sharing.
- Protect existing OptiScaler installations. ANR uninstall cleans owned settings/logs while retaining other plugins and unknown files; also clean interrupted nested configuration writes.
- Preserve the current UI and independent Windows/Linux update channels. The full ANR package is for games without OptiScaler; existing installations need the upstream addon route. Actual compatibility depends on the game, driver and hardware.

## 4.3.33

- Adapt RTX Encore 2.4.0 per-pass neural rendering placement and 33–100% custom DLSS scaling, including shared presets.
- Pair the custom Delta Force 0.4.1 entry with private Streamline 2.14.16 and the bundled FG runtime. Add DLSS 5X/6X; keep 4X as the default and the XeSS maximum.
- Upgrade the previous custom revision in place while preserving settings. Track both private cache revisions per game; uninstalling and reinstalling restores defaults.
- Keep standard 0.4.1, legacy custom 0.3.5, other schemes, the current interface, update channels and combined download statistics.

## 4.3.32

- Add a custom Dlssg_for_sm86 0.4.1 Delta Force / Vulkan option while retaining custom 0.3.5 and standard 0.4.1. Improve bridge resource reuse, retirement and budget handling.
- Integrate MFG Unlocker 1.7.1 NR appearance and character settings, diagnostic logging and player-preset sharing. Standalone DLL installation remains unchanged.
- Plugin mode can back up and update the paired host in a complete existing OptiScaler 10 setup, restoring the original on uninstall. It does not install the entire OptiScaler package.
- Add a separate Linux AppImage update channel with integrity checks, startup confirmation and failure recovery. Earlier Linux versions require one manual download. Preserve Windows UI, rendering and update channels.

## 4.3.31

- Integrate RTX Encore 2.3.0 NR Final image, game motion vectors, exposure modes, FSR 1 and four XeFG pacing controls. Use updated defaults for fresh installs while preserving explicit settings, JSONC comments and unknown fields during upgrades.
- Extend player-preset sharing to Encore 2.3.0 while retaining older protocols; install, update and restore companion runtimes according to the game and selected components.
- Show the Dlssg_for_sm86 0.4.1 engine explanation only for XeSS: the game still needs DLSS super resolution and DLSS frame generation enabled. The default DLSS selection has no extra explanation.
- Merge experimental Linux / AppImage support for Windows games in an explicitly selected Wine / Proton prefix. Retain Windows rendering, signing, automatic updates and other patch schemes.
- Update both READMEs with GPU support ranges, Linux limitations and Rust / GPUI badges, retaining the combined download counter.

## 4.3.30

- Update GPUI Kit to 0.9.1 and GPUI Fast to 0.1.14, incorporating improvements to input, text selection and glyphs, sliders, accessibility and rendering.
- Refine settings language switching: refresh the search prompt in place while preserving the current page, and add a localized accessibility label to the font-size slider.
- Retain the GamePP monitoring compatibility fix, Direct3D 11 GPU acceleration, and existing patch and download features.
- Credit HeyBox creator “落日无序的米莉安” in About and both READMEs for sharing the manager and creating tutorials.

## 4.3.29

- Fix discoloration across the left game library when GamePP monitoring is enabled.
- Present the manager's opaque windows through HWND swap chains while retaining Direct3D 11 GPU acceleration and GPUI Fast rendering. Preserve existing themes, child windows and patch operations.
- Repair cloud build and game-name refresh checks, prevent Windows line-ending conversion from breaking catalog digests, and keep the name catalog and recommendation-service directory in sync.

## 4.3.28

- Integrate RTX Encore 2.2.0 with NIS, anti-aliasing, automatic frame generation and Overlay Studio controls, including versioned player-preset sharing. Preserve existing settings, comments and unknown fields.
- Use Chinese in-game menu defaults for fresh/default installations when the manager resolves to Chinese, while preserving an explicitly selected menu language.
- Select Encore components individually and remember choices per game. Preserve native Streamline; updating only frame generation or Intel components no longer replaces unselected components.
- Fix an unknown GPU scheduling state on hybrid laptops where scheduling is enabled on the discrete GPU but differs on integrated adapters. Preserve failed-query safeguards and restart notifications.
- Center notifications at the top and render release-note Markdown headings and lists. Success and user cancellation dismiss after 2 seconds; errors remain until dismissed.
- Simplify GPU information: show the NVIDIA mark and model normally, or the modified model with an alias icon/label. Preserve other schemes, restoration and long-term update channels.

## 4.3.27

- Fix old player-shared parameters being reapplied after uninstalling and manually reinstalling a patch. A complete uninstall clears its saved parameters and drafts; retain new edits made before reinstalling and settings of installations that remain present.
- Read back the actual settings after installation and guard fresh installs against stale caches, including clicks before the background refresh completes.
- Allow Encore 2.x to replenish its shared ray-reconstruction runtime after uninstall, while retaining checks for other schemes and original-file restoration.

## 4.3.26

- Detect actual patch-file holders before uninstall, including external helpers retaining Encore logs. Confirm once to end the listed processes and retry; recover older incomplete uninstall records while preserving other games, unknown files and system services.
- Fix installation targeting when checked games differ from the game shown in the inspector. Inspector actions target only that game; checked rows use explicit batch actions.
- Add the NVIDIA mark with compact Actual/Alias tags, searchable desktop and CMP display names, and a reminder to restore the GPU name before driver updates. Thicken the recommendation border.
- Reset by uninstalling recorded patches and restoring runtimes and GPU names before clearing app data. Delete reset backups after a successful restart; retain recovery records on failure.
- Support RTX Encore 2.1.0, including live XeFG source pacing and version-gated parameter sharing. Preserve existing settings, comments and unknown fields.
- Ask for independent added frame-generation and reconstruction engines on first install, with no preselection; keep settings on updates. Distinguish native super resolution from frame generation, complete runtimes at their actual locations and preserve the game's interposer.
- Show a centered, cancellable download overlay with completed counts and a compact waiting/downloading/completed file list. Count shared ZIPs once and hide after all downloads finish; keep installation results and errors in top-right Alert notifications.
- Move recommendation border colors smoothly around an antialiased rounded path over 8 seconds, with continuous color joins and no animation restart when opening menus. Respect reduced motion.
- Restore live scan paths, directory counts and cancellation above the game list. On first launch, handle available updates first, then offer a one-time full scan in a centered dialog; shorten redundant interface copy.
- Preserve native Rust downloads, other patch schemes, original-file restoration and long-term update channels.

## 4.3.25

- Replace the bundled aria2c executable with in-process Rust HTTP transfers, removing the external downloader startup dependency.
- Use bounded concurrency, resumable blocks and retries for patches, runtimes and manager updates; fall back to a single stream when a server cannot serve ranges.
- Preserve source preferences, verified cache reuse, size/SHA-256 checks and update signature verification. Cancellation, retries and concurrent requests never treat partial output as installable.
- Keep the existing UI, game deployment and uninstall behavior, and long-term update channels.

## 4.3.24

- Show native Streamline plugin versions separately from the preserved game interposer. Clarify the distinction between native frame generation and Encore's optional added engine.
- Keep the original full uninstall behavior: remove patch settings and owned logs. Clean empty manager cache folders for all patch schemes, including leftovers from older releases, while preserving unknown files and backups.
- Keep runtime rows readable in smaller windows and scale the new controls with the application's font setting.

## 4.3.23

- Show the selected patch, parameters and runtimes beside the recommendation install button. Lock installation options while processing so the displayed selection stays consistent with the running task.
- Show the latest edit date on revised player recommendations instead of only the original publication date.
- Complete Encore 2.x runtime dependencies at their detected game locations. Update native Streamline plugins as a matched set while preserving the game's interposer; keep added frame generation separate from native integrations.
- Add a runtime repair action for existing Encore installs. Preserve original backups, support missing managed files and multiple deployment folders, and restore owned components on removal.
- Use a separate bounded installation scan for large games, include native DirectSR plugins, and validate Streamline layouts before updating SR/RR.

## 4.3.22

- Fix runtime version selection targeting another game after changing the library selection with a runtime window open. Update TLS, certificate, ZIP and XML dependencies with security fixes; remove unused dependencies from the retired community implementation.
- Support RTX Encore 2.0.1, including experimental DLSS/XeSS reconstruction, Neural Rendering and frame generation for games without native integration. Keep these features off by default and check required components before applying settings.
- Add the matched NVIDIA Streamline 2.14.16 / DLSS-G 310.9.16 package for added frame generation. Protect native integrations, track all six files together, and restore manager-owned components on uninstall, including multiple game folders and ASI installations.
- Preserve JSONC comments, menu state and learned pacing. Support automatic X3/X4 pacing, Ultra 75% scaling, four motion estimators and eleven menu languages; extend parameter/runtime sharing while keeping older clients compatible.
- Retain the existing interface, other patch schemes and the permanent 4.3.21 update bridge. This and future releases use the single `RTXManager.exe` download.

## 4.3.21

- Introduce a permanent update bridge: older clients first upgrade to 4.3.21; new clients use a separate update channel with the fixed `RTXManager.exe` filename. Starting with 4.3.22, each release needs only one EXE.
- Preserve existing install paths, shortcuts, signature verification and startup rollback. Correct the update dialog's filename description. Published 4.3.20 assets remain unchanged.

## 4.3.20

- Fix MFG Unlocker 1.7.0 rejecting the entire configuration when the manager writes `optiScalerUi: "auto"` (#18). Automatic mode now omits this field; applying parameters also repairs affected existing configs without clearing the cache.
- Add an optional one-time migration to `RTXManager.exe` in Settings, preserving recognized shortcut arguments and restoring the original filename on failure. Keep the existing update manifest compatible with older clients.

## 4.3.19

- Upgrade GPUI Kit to 0.9.0 and GPUI Fast to 0.1.13; preserve the manager's Windows compatibility patches.
- Check shared runtime compatibility before installation. Unsupported DLSSNR or standalone XeSS is explained in the details window, with an option to deselect runtimes.
- Open the install-options menu above its button. Automatic updates retain the installed EXE filename to preserve shortcuts (#17).

## 4.3.18

- Support RTX Encore 1.5.3: three-way V-Sync control, RR preset F (RR2), and updated Tensor Core requirements. Keep options tied to the installed patch version.
- Convert legacy V-Sync settings and player shares without losing comments, unknown fields or menu state. Retire the RTX 20 Smooth Motion variant selector from Encore 1.5.1 onward.
- Extend player parameter sharing while preserving older clients. Bound cache reads and fall back to an earlier valid cache if the newest one is damaged.
- Preserve the existing interface, other patch schemes and private runtime deployment paths.

## 4.3.17

- Add the Bilibili profile of 坏坏的帅帅啊 to About and project acknowledgements.
- Fix language and other dropdown choices being cancelled by focus loss between mouse-down and mouse-up. Preserve outside-click focus clearing, Tab navigation and multi-window behavior.
- Refresh the Settings search placeholder immediately when switching languages, with prompts for all five interface languages.
- Support RTX Encore 1.5.0: separate XeSS and XeFG Tensor Core controls, native Intel FG to DLSS-FG selection, Reflex mode and latency metrics. Gate settings by installed patch version and preserve JSONC comments, unknown fields and menu state.
- Fix orphaned Dlssg_for_sm86 private components blocking reinstallation after a 0.4.0 uninstall. Recognize shipped private files, retain ownership for changed files, and offer scoped cleanup review instead of reporting a completed uninstall.
- Include new Encore session diagnostics and game-specific MFG fault/hang dumps in uninstall cleanup. Preserve unrelated files, manual captures, other games and shared caches.
- Extend player preset sharing for the new Encore settings while preserving older clients and existing player data.

## 4.3.16

- Show the renamed GPU only while its name differs from the original, and hide it after restoration. Remove empty GPU-scheduling feedback space to leave more room for patch options.
- Fix unresponsive main-window controls after opening the theme picker and closing the separate Settings window. Cancel, confirmation and Esc now finish theme previews correctly.
- Track theme-preview ownership separately from utility-window creation and reconcile modal state with live windows. Closing an unrelated window preserves the active interaction; recover stale interaction locks without discarding pending parameters.
- Fix an unused-function warning in Release builds of the Windows rendering dependency.

## 4.3.15

- Fresh Dlssg_for_sm86 installations use the new bundle defaults after uninstalling, instead of replaying cached 0.4.0 values such as Optimized=2 into 0.4.1. Preserve existing installations and explicit edits. Align the GPU identity fields and separate sidebar selection backgrounds.
- Fix multi-window control and dropdown routing, keep preset sections stable when expanding advanced options, and use proportionate vector logos. Show actual and renamed GPU names separately.
- Keep player recommendations in a standalone window after installation. Combine installation into one split button with independent patch, parameter and runtime selections. Patch removal also restores manager-owned DLSS SR/RR/FG originals; preserve externally changed files for review.
- Fix recommendation installation: read Windows runtime versions after closing temporary writers. Keep mixed or unlisted native game components with an explicit notice while installing the patch and applying shared parameters.
- Move preferences into a separate GPUI Kit Settings window with search, categorized pages and a redesigned About page with the app logo. Align full recommendation details and sharing confirmation in compact tables that follow the configured font size; retain the previous DLSS/XeSS runtime window. Fix a possible exit when accessibility queries overlap window destruction.
- Complete preset sharing for the MFG-Unlocker 1.6.1 compatibility option: capture applied settings, compare changed values, install the scheme alone, apply parameters alone or install and apply across game folders. Keep 1.7.0 available and reject settings unsupported by 1.6.1.
- Preserve older clients' browsing and edits without discarding newer shared parameters. Retain existing offline recommendations when upgrading.
- Retain Encore 1.4.5, which includes the 1.4.3 Streamline, Intel component recognition and NR input fixes. No configuration reset or extra patch downgrade is required; preserve original game files.

## 4.3.14

- Support the complete Dlssg_for_sm86 0.4.1 bundle, with XeSS 2X–4X, coarse flow from 4K and strict/automatic HUD-less input. Fresh installs default to Optimized=1, preset A and SR off. XeSS uses the bundled backend without extra Intel DLLs.
- Keep installed 0.4.0 and 0.4.1 parameter contracts separate. Preserve configuration, comments and unknown fields during upgrades, migrate legacy HUD-less semantics once, and require a choice for SR modes without an equivalent. Retain transaction recovery.
- Version shared 0.4.1 presets, explain legacy conversions and preserve parameters unseen by older clients. Clean the game's new logs and frame timings while retaining shared JIT caches, other mods and manual captures.
- Integrate RTX Encore 1.4.5 and clarify Smooth Motion GPU/driver requirements, restart behavior and estimated counters without resetting JSONC settings. Prevent stale catalogs from downgrading the bundled baseline.

## 4.3.13

- Fix runtime ownership checks for Windows paths with mixed separators or casing. Recognize existing DLSS/XeSS backups without editing old records; preserve game boundaries, link rejection and file-hash checks during updates and recovery (#15).
- Upgrade GPUI Kit to 0.8.1 while retaining the manager's Windows startup, DPI and font compatibility patches.
- Redesign complete player setups with game icon/title, compact parameter and runtime tables, and full-width notes. Stack the tables on narrow windows or larger font settings; keep actions accessible while scrolling.
- Synchronize recommendation and DLSS/XeSS windows with the configured font size. Use a continuously breathing players icon and a fine animated gradient border; retain hover/pressed states and respect motion settings.
- Raise sharing notes to 5,000 Unicode characters. Older clients retain a 500-character preview and cannot accidentally erase unseen long notes.
- Integrate the Encore 1.4.4 resource catalog. No documented configuration migration is required; retain existing values, comments and unknown fields. Keep original game compiler and Streamline files.

## 4.3.12

- Rebuild recommendation connections on refresh, honor Windows system proxies, and recover failed reads with IPv4 and an origin fallback that retains HTTPS hostname verification. Keep email, vote and share submissions from being automatically replayed.
- Remember the last successful route across windows and restarts, avoiding repeated failed-route timeouts. Fall back again if that route stops working.
- Distinguish connection timeouts and CDN web pages from API responses. Preserve old anonymous caches and login state, and replace cached recommendations after a successful refresh. Keep a small local connection report without account or game data.
- Do not claim a game has no shared setups when loading failed.

## 4.3.11

- Share applied preset parameters with player recommendations. Show only changed settings in a compact default-to-player comparison, with separate Install and apply, Install scheme only, and Apply parameters only actions. Validate patch compatibility and runtime dependencies before applying across game folders.
- Visualize numeric changes with comparison bars and discrete settings with value chips. Share installed DLSS / XeSS versions and their sources; complete setup uses matching supported versions instead of silently substituting newer files. Explain unavailable versions while keeping scheme-only installation available.
- Compact the standalone DLSS / XeSS runtime window and add interactive folder buttons. Keep downloads, failures and retry controls in the same window.
- Improve safe shutdown while cancelled update requests or utility windows remain active. Preserve waits for game-file writes and settings saves.
- Refresh administration with a responsive light blue list/detail layout for desktop and mobile, parameter comparisons and runtime inventories. Preserve moderation, game associations and older-client support.

## 4.3.10

- Support MFG Unlocker 1.7.0 and RTX Encore 1.4.2, including their DLSS neural rendering, XeSS multi-frame generation and new settings. Preserve existing values, comments and unknown fields; gate settings by the installed patch version.
- Move DLSS / XeSS runtime management into a movable standalone window that retains progress and results for consecutive operations. SR/RR/FG support current → target version comparison, historical versions, backup/update and restore.
- Synchronize official NVIDIA SR/RR/FG catalogs to GitHub/GitCode daily. Recommend 310.9.16 and offer verified 310.9.1 history; keep Intel 3.0.2 and DLSSNR 310.9.16 tied to patch compatibility.
- Fix stale caches leaving version selectors disabled after a successful refresh. Load catalogs asynchronously with retry and cache fallback, and improve cleanup when the utility window closes.
- Manage DLSSNR installation/removal in the runtime window; unify Installed / Not installed and DLSSNR / XeSS labels. Preserve private patch directories, per-folder settings and recovery records.
- Fix the old configuration-size limit for Encore snapshots after new settings were added; display the actual sm86-7 Vulkan package. Retain the native UI and combined download statistics.

## 4.3.9

- Support RTX Encore 1.3.0: opt-in foveated NR with four custom controls, and the experimental RTX 20 Smooth Motion V1/V2 selector (NVIDIA 621.01, DX12; restart required). Show controls only for supported patch versions.
- Retire OpenNR settings for 1.3.0 while keeping older installations editable. Upgrading an OpenNR configuration turns NR off and explains how to enable NVIDIA NR explicitly; preserve comments, unknown fields, per-directory settings and transaction recovery.
- Keep the 4.3.8 native interface. Add the online-game injection risk notice, improve game-name candidate searches with missing spaces or punctuation, and clarify that settings in player notes require manual configuration. NR runtime remains 310.9.16.

- Choose the download source in Settings; remove the duplicate sidebar selector. Patches, NR runtimes and manager updates follow that preference, retaining fallback sources and offline caches. Match the risk notice to the smaller text above it.

## 4.3.8

- Support RTX Encore 1.2.2 with post-reconstruction sharpening mode and strength, off by default and shown only for supported versions. Preserve configuration/comments and complete bundles with dedicated proxies and shared Intel runtimes.
- Refine the compact native layout: consistent settings icons and independent columns; clearer DLL entries and player hardware in recommendation details, retaining full notes and fixed footer actions.
- Reorganize Settings into Appearance, Software updates, Game library and Cache maintenance, with aligned controls, a theme shortcut and a responsive single-column layout for smaller windows or larger text.
- Fix recommendations remaining on offline records after a retained email session becomes invalid. Clear the rejected session and fetch public setups again; sign in when sharing or rating. Distinguish login expiry from connection failures.
- Prevent a delayed recommendation request from clearing a newer sign-in. Keep local sign-out available during service outages and report errors saving the sign-out state.
- Preserve pending parameter changes after a partial multi-folder apply; a successful first folder no longer hides failures in other folders.
- Animate the sidebar's SVG thumbs-up when selecting a game or hovering over Player recommendations. Interface animations default to On; explicitly saved System/On/Off choices are preserved.

## 4.3.7

- Keep recommendation cards compact with a direct "View full details" button and legible default avatars. Present setup details in a compact table, with full-length notes, copying and fixed actions. Add a brief entrance fade to the recommendation button. Default to font size 13 while preserving saved preferences. Update to Encore 1.2.1, hide its retired compatibility policy and clarify Vulkan engine switching.

- Support RTX Encore 1.2.0: experimental XeSS/XeFG engines, SR input controls and per-pass NR tuning. Gate new settings by the installed patch version and preserve JSONC comments and unknown fields. NR remains on 310.9.16.
- Include official Intel runtimes in the complete Encore bundle, in a private directory with transaction recovery and ownership-based removal. Clean generated frame-time JSONL logs while retaining game-owned files.
- Display recommendation publication dates and rank by useful votes. Selecting a setup that needs a GPU display-name change opens explicit guidance and retains the requirement in the inspector.
- Keep historical shares readable. Confirm use of a newer version of the same project; retain the author's tested version. Removed projects and unavailable loaders cannot be applied automatically. The service remains compatible with older clients.


## 4.3.6

- Fix the Windows file picker rejecting some protected Xbox / Game Pass executables before validation. Recognize the sp26 renderer under the known COD package identity, retaining manifest, architecture and directory checks without substituting launchers or changing game permissions.
- Reuse verified game identities for recommendations, including recognized non-Steam games. Choose once when uncertain and correct the association later. Shares can specify platform and edition; administrators can associate game aliases and undo the latest association without losing setups or feedback.

- Add reversible reports with reasons and temporary hiding after reports from three distinct verified emails, pending admin review. Monitor the verification-email service. Recognize the standalone Wuthering Waves client by its installation directory without renaming unrelated Client executables.
- Add per-game recommendation cards, collapsed by default, with patch schemes, DLL entries, GPU-name guidance and NR. Preview before choosing a setup; verify an email to share notes or leave reversible useful/not-useful feedback. Authors can edit or delete their own shares, retaining feedback across edits. Select common email suffixes. Administrators can search, filter suspected duplicates, hide or delete setups. Retain a local browsing cache for outages.
- Upgrade GPUI Kit to 0.8.0 and GPUI Fast to 0.1.10, incorporating upstream text layout, dropdown, tooltip and retained-rendering fixes.
- Retain the current layout, font sizing, resizable sidebar and mouse/Tab focus behavior. Rebase the manager's Windows startup, DPI and font compatibility patches onto the new renderer.
- Show full deployment paths in the library, wrapping long paths. Slightly enlarge game icons and scale them with the font size. Open each folder with its folder icon; double-clicking a game row no longer opens a folder.
- Add folder hover/open feedback, place NR status alongside deployment status and remove its tooltip. Recognize the WeGame QQ Speed installation and its 64-bit game executable without requiring DLSS components.
- Extend discovery to Godot, Source/Source 2 and verified CRYENGINE layouts, and use platform-declared game entries independently of DLSS. Exclude additional launchers, tools and servers; match folder-button hover/press feedback to the parameter-settings button.
- Fix NR installation reaching only the first folder of a multi-folder game. Reuse one download across all deployment folders and remove owned NR from all of them, preserving per-folder ownership and original-file restoration. The inspector distinguishes partial from complete installation.
- Existing patch resources and per-game configurations remain unchanged.
- Replace generic review warnings with specific causes and per-game actions. Residual cleanup explains its scope before execution, preserves working folders and independent NR, and stops if a patch has been reinstalled. Technical file details remain available in a collapsed section.
- Recover legacy single-DLL records saved during failed cleanup, retaining file-scope validation so cleanup can be retried after files are unlocked.

## 4.3.5

- Support MFG Unlocker 1.6.1: DLSS SR/RR presets, RTX 30 pacing and an experimental per-game FG option. Preserve unknown JSON/INI fields and recover interrupted edits. New settings require MFG 1.6+.
- Remove this game’s MFG current/previous logs and interval traces from both its executable directory and the legacy TEMP location; preserve other games and unknown files.
- Update RTX Encore resources to 1.1.4, including the Witcher 3 DX12 startup fix from 1.1.3 and the neural-rendering flicker/menu-cursor fixes from 1.1.4. Keep the existing configuration protocol and NR 310.9.16. Game upgrades remain user initiated.

## 4.3.4

- Fix [#11](https://github.com/pandaligx/RTX-FG-Manager/issues/11): installed patch versions in the game library now use deployment records, matching the per-folder tooltip. Updating the manager or cloud catalog no longer makes an older installed patch appear updated; different installed versions across folders remain visible.

## 4.3.3

- Show one path line per deployment folder in compact game rows, with rescan updates saved. Deployment status sits between the game name and paths at the same text size. A compact gear beside the name opens parameter settings with hover, pressed and open feedback.
- Expand game naming through launcher records, local localized metadata and reviewed multi-signal rules. Add offline Chinese names, manual overrides and bilingual search; preserve uncertain originals. The GitHub/GitCode name catalog can update independently.
- Move GPU model editing into a centered dialog opened from the inspector. Mouse interaction has no focus ring; Tab navigation retains a thin border.
- Clear pending edits when values return to their original state. Discard unapplied drafts without repeated restart warnings; provide owned-cleanup details and retry.
- Improve Xbox/GDK identity, protected-executable guidance and Minecraft Launcher icons. Add the hardware-accelerated GPU scheduling switch with reboot feedback that clears when reverted to the current boot state.
- Support RTX Encore 1.1.2's smooth X3/X4 field migration. Recommend Neural Rendering 310.9.16 while retaining explicit older-version selection and recovery.

See [game naming coverage and limits](docs/game-names.md). Updating the manager does not automatically replace installed game patches.

## 4.3.2

- Drag game rows to reorder the library; save the order and retain positions on rescan. Removal confirmation shows game icons, display names and paths using the configured font size.
- Hide terminal `.exe` suffixes consistently in game labels while preserving real paths.
- Exclude D3D12 compiler helpers and prefer The Witcher 3's `bin/x64_dx12/witcher3.exe`; repair saved targets and retain cleanup access to previously managed folders.
- Adapt signed RTX Encore 1.1.0: Fast SR, NR A/B models, NR hotkey and legacy preset migration, preserving comments, unknown fields and menu state.
- Offer optional NR 310.8.0 / 310.9.16 downloads with GitCode/GitHub fallback, verified cache, original-file backup and uninstall recovery. NR remains off by default; game output/depth requirements still apply.
- Clean owned Encore session status files while retaining unknown/manual files. Raise the complete-archive size limit and prevent stale catalogs from downgrading bundled resources.
- Compact DLSS Neural Rendering sidebar with installed status and independent uninstall; broaden bounded DLSS component discovery for engine/plugin layouts.
- Keep pending-edit feedback, reset controls and Apply in a fixed parameter footer. Warn before closing with unapplied changes; valid drafts remain available.
- Explain pending game cleanup and offer scoped retry. List blocking background processes and allow confirmed, identity-checked termination followed by retry.

See [Encore 1.1.0 and Neural Rendering](docs/encore-1.1.0.md). Manager checks do not establish game/GPU compatibility or performance.

## 4.3.1

- Adapt signed RTX Encore 1.0.0 stable and MFG-Unlocker 1.5.0-hotfix.1, retaining the complete dlssg_for_sm86 0.4.0 and custom Delta Force/Vulkan routes.
- Add three Encore opt-in controls: disableInGameMenu, logDxgiWrappers and crashDetails. All default off and require restart. Preserve existing JSONC bytes on upgrade, including comments and menu state.
- Recognize Encore's generated session dump filenames during owned uninstall; retain unknown/manual captures and files beyond the safe cleanup size bound.
- Rework navigation and inspector layout: default compact sidebar, static brand, resizable panels, game title/icon, GPU/HAGS on the right, theme switch in the title bar, and font size 12–18. Fix title-bar misalignment after resizing text.
- Remove community recommendations, embedded help and the bottom log panel. Restore the single configuration editor. Retire initial/0.2.6 new-install choices and the GPU-series selector; retain legacy cleanup.
- Permit multiple supported DLL entries while preserving ASI/plugin exclusivity. Remove game uses a trash icon without a count. Correct duplicate Encore version headings and dropdown/tooltip layout.
- Fix metadata requests on services rejecting HEAD. Prefer GitCode, then GitHub. Distribute each scheme as one complete ZIP in the fixed Resources release; retain compatible older-client manifests.
- Rebuild English/Chinese documentation with current workflows, menus, recovery guidance and retained GitHub download badges.

Manager updates do not automatically replace game patches. Validation covers file/configuration transactions and the Windows UI; it is not game/GPU or anti-cheat validation.

## 4.3.0

- Changelog opens online release notes using the domestic/GitHub source preference. Remove the old embedded changelog dialog so published notes can change independently of client signing.

- dlssg_for_sm86 0.4.0, MFG Unlocker 1.5.0 and RTX Encore rc.3, retaining legacy schemes and managed configuration migration.
- Transactional component deployment, dedicated proxies/ASI, exclusive OptiScaler 10 plugin mode with conditional restoration, and game-owned log cleanup.
- Advisory GPU detection with unrestricted scheme selection and manual legacy component choice.
- Retire the first-release installation option while preserving legacy recognition and cleanup; interactive web help covers all six remaining schemes.
- Separate Player configurations entry with simplified sharing; local settings, named configurations, selected import diffs, exact-byte undo and operation history remain under Preset parameters.
- Independently updated offline HTML help with WebView2 and browser fallback.
- Independent signed community identities; match only GPU model and driver version, then working confirmations and likes. Refresh every 30 seconds, with publication preview, revision-specific interactions and moderation.
- GitCode domestic resources, GitHub fallback and Gitee transition; older client metadata remains compatible.

Released on 2026-10-15. These changes do not establish game/GPU performance or anti-cheat compatibility. The community and embedded help described here were removed in 4.3.1.

## 4.2.9

Adapt [RTX MFG 1.4.2](https://github.com/dashdogy/RTX40MFG-Unlock/releases/tag/v1.4.2) and [RTX Encore 1.0.0-beta.2](https://github.com/SilyNoMeta/rtx-encore), which succeeds DLSSG-Transfusion 1.4.5.3. Existing scheme identities and per-game selections are retained.

- **RTX40 MFG · 1.4.2** improves experimental path-traced hair detection in The Witcher 3 after a game update made the option unavailable. Use `winmm.dll` beside `witcher3.exe`. The manager keeps this scheme RTX40-only; Vulkan is experimental and lacks Dynamic MFG.
- Preserve settings when upgrading RTX MFG to a newer version with a valid manager record and the same scheme and DLL entry. Exit the game, then choose **Install and apply**. Ownership checks protect unknown modifications instead of overwriting them.
- Encore uses one signed universal DLL with one of 19 loader names selected. Byte-preserving copying and renaming retain its signature; this does not apply to separately compiled alternative-proxies or ASI files. ASI is not deployed. Filenames do not add graphics API support.
- Bink entries require original game components beside the patch as `binkw64Hooked.dll` / `bink2w64Hooked.dll`. Existing files are protected; the manager does not rename or delete original Bink files.
- Add separate JSONC v4 and advanced controls for frame generation, Smooth Motion, super resolution, Neural Rendering, menus/shortcuts, statistics and compatibility using the actual configuration fields. Write explicit user edits only, preserving comments, unknown fields, menu state and inactive settings instead of overwriting game-side values with defaults.
- Upgrade valid manager-owned Transfusion installs in place after the game exits: back up the DLL, JSONC and record before migrating to `rtx-encore.jsonc`. Failures roll back; interrupted transactions recover from the journal. Unknown changes or altered backups are retained and reported. The stable ID neither mislabels old DLLs as upgraded nor permits new parameters to be written into the old protocol.
- The native menu opens once initially and then toggles with **Insert**, without ReShade. RTX40 MFG's **Backspace** menu remains separate. Shorten five-language help into eight practical sections while retaining contents, scrolling and copy support. Update actual deployment labels and the full `1.0.0-beta.2` version display.
- Include upstream third-party notices in each Encore ZIP and deployment. Removal handles owned patch files, configuration, matching notices and recognized logs while preserving unknown files, original Bink components, shared components and user-supplied NVIDIA DLLs.

**NR defaults to off** and requires user-supplied NVIDIA `nvngx_dlssnr.dll` **310.8.0** with DLSS SR/DLAA enabled in game; the manager does not distribute that file. RTX20 remains experimental. Open, precision, multiple passes and optimization options require target-game checks for performance and image trade-offs. **Smooth Motion defaults to off**; this unlock route requires RTX30 and exactly **617.42 / 617.14 / 616.92 / 616.64**. Upstream reports actual game validation only for **617.14**. A DX11/DX12/Vulkan menu does not imply every feature works in every game, and renaming adds no API capabilities.

Updating the manager alone never replaces game DLLs. Use Install and apply for the Transfusion migration or an eligible RTX MFG upgrade. Changing schemes or DLL entries still requires removal of the old patch; different DLL versions of an existing Encore install retain their prior removal requirement. This release has no new target-game or GPU validation; manager and offline file checks are not game compatibility or performance results.

## 4.2.8

Compared with 4.2.7, this release fixes six manager issues, adds RTX40 selection to the Delta Force scheme and replaces the help pages with a seven-section Markdown guide.

- Check all associated game processes when a custom plugin folder is used, covering installation, parameter changes and removal.
- Wait cancellably when DLL preparation and manager downloads share the cache, instead of immediately failing on contention; report a timeout with a retry instruction.
- Keep the newest successful cloud catalog received during scanning, file selection or deployment, then apply it after the operation. The active operation keeps its original settings.
- Refresh search indices when rescanning changes game contents or order, even if the number of games stays the same.
- Report cleanup as incomplete when temporary files await verification or caches still need removal. Show a warning and retain ownership records for retry.
- Exclude Unreal server builds with suffixes such as `Win64-Shipping` from game detection while retaining legitimate game names.
- Allow **RTX40 (SM89)** selection only for **0.3.5 · Delta Force**. Reuse the existing signed DLLs without rebuilding them or modifying device IDs. Original Github upstream remains the default, and other schemes retain their GPU ranges.
- Reorganize offline help into seven sections with Markdown headings, steps and tips, a contents list, scrolling, copy support and a narrow-window layout in all five languages.

Updating the manager preserves the game library and preferences and does not automatically replace game DLLs. Existing signed DLLs and cloud packages are unchanged. Compatibility, image quality, multipliers and performance still depend on the game, driver and GPU; no result is generalized to all hardware. **The reported RTX3060 6GB VRAM issue is not fixed by this release.**

## 4.2.7

- Fix update checks failing when the Gitee release API returns HTTP 403 due to rate limits. Domestic-first checks now use the repository's static `update.json`, without credentials or an API call.
- Fall back to GitHub on failed connections or invalid metadata. Preserve explicit GitHub preference and the legacy GitHub Release manifest endpoint. Failed checks never report that the app is up to date.
- Promote the static manifest only after release files on both sites are verified. File-size, SHA-256, version and Windows signature checks remain required.
- Add published 4.2.6 notes to offline history. Game DLLs, presets, deployment and removal behavior are unchanged.

An older client that cannot reach either update source needs one manual EXE download to receive this fix. Version 4.2.5's "manager update required" message for newer schemes protects against unsupported configuration formats.

## 4.2.6

Compared with 4.2.5, this release adds live theme previews, custom plugin folders,
in-app release history and a separate DLSSG-Transfusion integration.

- Upgrade to GPUI Kit 0.7.1 with GPUI Fast 0.1.2. Retain Windows first-frame, DPI and font compatibility adjustments, including operation without an external ICU runtime.
- Embed 21 GPUI Kit theme sets: 36 variants plus two defaults, for 38 offline color schemes. Open the sidebar palette for one searchable, scrollable list. Hover or use arrow keys to preview, click/Enter to save, or Esc/click outside to restore. System mode remembers light/dark choices separately; the list adapts to shorter windows and outside clicks do not activate controls underneath.
- Add custom deployment folders associated with the selected game's real EXE, including plugin directories without an EXE. Preserve game-process checks, settings, other MOD files and ownership-based removal.
- Request Windows administrator permission at startup, while retaining the existing updater entry path and user data location. Cancelling the UAC prompt stops startup.
- Keep a compatible scheme when switching RTX20/30/40, otherwise choose an available scheme. Disable unsupported choices and add links to the relevant projects.
- Update RTX40 MFG from 1.3.3 Hotfix 2 to 1.4.1 Hotfix 1, retaining its independent JSON profile and RTX40 restriction. Add VSync and a fixed-mode Reflex FPS limit; Dynamic uses its own target and preserves the inactive fixed limit. **The in-game Backspace menu remains upstream English.**
- Add DLSSG-Transfusion 1.4.5.3 with separate JSONC v3 settings. Select one matching `version.dll`, `dinput8.dll`, `dxgi.dll` or `winmm.dll` proxy; use Follow game, fixed 2X–6X or Dynamic mode. Preserve comments and unrelated settings. 5X/6X remain experimental; optional ASI/ReShade components and Smooth Motion controls are not bundled.
- Add current notes and offline history for 4.2.0–4.2.5 to Settings, with a version selector. Update prompts can display localized server notes while retaining support for older manifests without notes. Update five-language help.
- Exclude NVIDIA Vulkan diagnostic tools from game scanning and strengthen configuration-retention, log-cleanup and uninstall checks.

Updating the manager preserves the game library and preferences; it does not
automatically replace deployed game DLLs. Exit the game and uninstall its old
patch before installing a different version, scheme or entry.

Local format, Cargo check/test, strict Clippy and Release checks passed
(151 tests passed, 3 explicitly ignored), with final-build language/theme startup
and interactive Windows UI checks. No new physical-GPU, target-game or
cross-monitor validation is claimed. No CPU or game-performance gain has been
established; Transfusion RTX20 and older-GPU Vulkan paths still need physical testing.

## 4.2.5

- Compact the signed-backend resource replacement to reclaim obsolete file space: approximately 28.8 MiB for upstream 0.3.5 and 32.3 MiB for the Delta variant. Preserve the already-signed initial proxies.

- Remember the scheme and DLL entries for each game. Switching games restores
  that game's selection and presets; mixed batch installs use each game's own settings.
- Keep DLL entries in the right sidebar, following the selected game. Right-align
  the deployment badge above a compact, neutral Presets button. Use Small buttons
  consistently across the toolbar, settings, deployment actions and dialog footers.
  Separate edits awaiting application from the actual deployment badge; show real scheme names,
  proxy filenames and directory counts instead of mislabelling grouped installs R2.
- Add the separate RTX40MFG-Unlock 1.3.3 Hotfix 2 profile, using one renamed,
  signed universal DLL and its own JSON configuration. Preserve unrelated menu
  settings; require existing Streamline DLSS FG. Vulkan is experimental; Dynamic
  mode is DX12 only. Original game and other MOD files remain protected.
- Repackage both 0.3.5 groups and the two initial backends with code-identical
  signed internal backends. Update their extraction hashes and cleanup identities;
  all modified outer proxies are publisher-signed. Each contains one matching
  backend without duplicate storage. This addresses unsigned embedded backends,
  not a guarantee of anti-cheat acceptance or game compatibility.
- Update five-language help, protocol documentation and filesystem regressions.
  The default remains upstream 0.3.5; 0.2.6 and Dlssg-MFG-Vulkan DLLs are unchanged.
- Updating the manager preserves the library and preferences and does not replace
  deployed game DLLs automatically. Exit the game, uninstall its old patch, and
  reinstall the chosen scheme to obtain the newly signed backend package.

Format, Cargo check/test, strict Clippy and Release build passed, with Windows
loader and five-language UI checks. No new physical RTX20/30/40 game validation
is claimed; RTX40 Bink entry loading was skipped without original game components.

## 4.2.4

- Group verified game executables by installation into one library entry. When
  a game uses rendering executables in multiple directories, installation and
  removal process each directory; duplicate EXEs in one directory deploy once.
- Recognize Steam installations from bounded local manifests, select the
  rendering EXE, and exclude the Steam client, protected launchers (including
  Shipping-suffixed anti-cheat launchers), support tools and common game tools
  from automatic deployment. Separate Unreal projects sharing one Engine are
  kept apart. Manual EXE addition remains available.
- Fold older duplicate scan entries into the game card while preserving saved
  presets, selection and ownership-based uninstall access for old deployments.
  Parameter application covers all deployed directories in the group, but
  refuses incomplete or mixed-scheme groups instead of reporting false success.
- Update the five-language help text. No game DLL or cloud catalog changes.

## 4.2.3

Compared with 4.2.2, this release improves domestic-first downloads, per-game
presets and game discovery, and publishes the Rust manager source with automated
GitHub/Gitee cloud maintenance. The existing signed game DLLs are unchanged.

### Downloads and updates

- Apply the current route preference when downloading, even after checking on
  another mirror. Handle public Gitee APIs that reject HEAD but accept anonymous
  GET, so a working domestic endpoint is not incorrectly skipped.

- Share one download preference across catalogs, patch ZIPs and EXE updates.
  New installations try domestic Gitee first; an explicit GitHub preference is
  remembered. Body downloads use the included aria2 downloader.
- Show the current file, source, downloaded size and speed alongside compact
  circular progress. Report a failed or persistently slow source before falling
  back, while retaining resume, cancellation and integrity checks.
- Keep update size, SHA-256 and publisher-signature checks. Preserve the update
  format used by older managers; publish the new update manifest only after the
  signed EXE is uploaded and downloaded again for verification.

### Game library and presets

- Keep multiplier controls visible and fold advanced controls into a separate
  panel. Mark changed parameters as pending and allow applying only the current
  game's INI when the same scheme is already deployed.
- Correct MFG multiplier relationships and the enabled state of dynamic controls.
  Preserve separate settings for each game and scheme and keep unrelated INI
  fields and comments.
- Fix overly broad scanner exclusions for utility-like names and retain multiple
  game candidates in one directory. Record scan exclusions and update the library
  in batches without replacing install/uninstall safety checks with UI caches.
- Check running games and file conflicts before deployment. Batch results show
  successful, failed and unprocessed games separately.
- Make failed preference saves visible and retryable. Recover missing or malformed
  settings from the last successful backup when available, preserve damaged
  originals, and reject unknown schemas or unsafe paths.

### Source and cloud maintenance

- Publish the Rust manager source, pinned build inputs, build instructions and a
  Windows CI workflow. Retire the old Python/Tk application. The manager remains
  independent of Python at runtime; maintenance scripts are separate tools.
- Maintain cloud schemes in `cloud/schemes.json`. An automated workflow mirrors
  immutable ZIPs from the fixed GitHub resource release to Gitee, verifies both
  downloads, then publishes the index and catalog. Routine private-drive uploads
  are no longer needed; old resources remain available for older clients.
- Keep the manager source and documentation mirrored to Gitee. Gitee resource
  assets use a separate repository so resource releases cannot replace the
  manager's latest release seen by old clients.

### Validation boundaries

GPUI 0.6.6 was reviewed for compatibility; this release retains the existing
pinned component versions and Windows patches. It does not claim a GPUI upgrade,
new game DLL changes, additional GPU/game validation, or measured domestic
performance with the VPN disabled. Network speed depends on the actual route,
provider and proxy configuration; displayed source and speed help identify it.

Local formatting, Cargo check/test, strict Clippy and Release build completed.
A clean Git checkout with Windows line-ending conversion enabled passed all
102 default tests; three explicitly opt-in tests remained ignored. Exact-byte
catalog fixtures now survive that checkout. These results are not a claim that
the separate remote Windows CI run has completed every stage.

The existing signed aria2 binary is pinned as a build input. Publishing the
manager source does not recover aria2's unavailable historical source/build
records; see [third-party notices](THIRD_PARTY_NOTICES.txt).

Earlier published versions: [GitHub Releases](https://github.com/pandaligx/RTX-FG-Manager/releases).
