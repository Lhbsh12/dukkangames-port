# Third-Party & Upstream Attribution

Tequila is free and open-source software distributed under the GNU General Public License v3.0 or later ([LICENSE](LICENSE)).
In addition to Tequila's own development (**recompdev**, **Xmarc**), Tequila builds upon and adapts code and fixes from the following upstream open-source projects and community contributors:

## Upstream Projects
- **Tequila** `v1.1.0` (`https://github.com/recompdev/tequila`, GNU GPL v3): Native Direct3D 12 engine base.
- **vodka-continued** `1.1.3` (`https://codefloe.com/ClemEsBot1/vodka-continued`, GNU GPL v3.0-or-later, `licenses/Vodka-Continued-GPL-3.0.txt`): Classic Compatibility engine base (`DukkanGamesClassic.exe`).
- **VODKA** (`skuza-oss/vodka`, up to v0.8.1, GPL-3.0-or-later): base runtime, D3D12 translation layer, shader translator, launcher foundation and its translation system, v0.8.0/v0.8.1 memory, CPU and audio work, 8–10 GB VRAM pool and copy-slab fixes, non-blocking logging, and frame-limit defaults.
- **larp-more-better (LMB)** (up to v0.7.0, GPL-3.0-or-later): stability and crash guards (`crashguard`, `recguard`, `rtultra`, WDDM paging-stall watchdog), visual safety clamps, native ray-tile sorting fixes, whole-refresh VSync, lock-free 64 KiB shadow radix page table, the ray-tile sort group wait and the weather fix.
- **larp-more-better (LMB) v0.8.1 "Beer RR"** (GPL-3.0-or-later): opt-in raw reflections for DLSS Ray Reconstruction, the "Max Ray Tracing" option in Tequila (`LARP_RR_RAW_TITLE=beer`), including the translator's raw sibling programs.
- **larp-more-better (LMB) v0.8.1** (GPL-3.0-or-later): DualSense speaker, police radio, Bluetooth haptics and PS5 feel, ported to Tequila by **Ememas07**.
- **larp-more-better (LMB) v0.8.1** (GPL-3.0-or-later): draw distance held every frame, tree quality above the title's own, hair in the sun's shadow tiles, water disturber order, opt-in `LARP_FG_CAMERA=projection` camera mode, `max_tex_upgrades_per_frame` floor on 12+ GiB cards, and dedicated `PresentQueue` default cleanup.
- **VODKA** v0.9.0 (GPL-3.0-or-later): raw mouse wheel, key binding, settings, launcher configuration, DirectStorage retry and task queue fixes.
- **VODKA** v0.9.1 (GPL-3.0-or-later): the order textures and geometry are read in and the protection of the first two readers, lamp shadow tiles (by **hodenbaer**), two mission crash guards, no heap destroyed on a frame's thread when RAM runs low, SDR after a refused HDR10 swap chain, the DLSS model by graphics card and the Ray Reconstruction model kept with older drivers (by **skuzadev**).
- **VODKA** v0.9.2 (GPL-3.0-or-later): DLSS Neural Rendering relapse backoff (`2fd4ae3d47`, by **hombagay**) and runtime-only SDK path entries in the warm pipeline manifest (`d00d4e7b46`, by **hombagay**).
- **VODKA** `3592afcf` (GPL-3.0-or-later): the Aspect ratio choice of the launcher and the longer list of resolutions (by **skuzadev**).
- **Whiskey** (`nerofrizzy`, GPL-3.0-or-later): core v0.4.0 performance, streaming, shader, and submission optimization work, subrender worker expansion, and paired shadow improvements.
- **NEAT** (`clemthohere/NEAT-Xbox-compatibility-layer`, v0.2.0, GPL-3.0-or-later): opt-in raw sun and lamp shadows for Ray Reconstruction and the RR guide decode fix.
- **larp-weather-fix** (`sov87`, GPL-3.0-or-later, via larp-more-better): the weather cycle fix.
- **Beer** (`readmet3xt-lab/Beer-by-Foxhound`), **Darner** (`tyr0nsur/Darner`) and **DarlingLucia** (GPL-3.0-or-later): smaller fixes adapted in earlier releases.

## Libraries & Community Contributions
- **D3D12 Memory Allocator (D3D12MA)** by **AMD** (MIT): GPU memory allocation backend (see `licenses/D3D12MA-LICENSE.txt` and `licenses/D3D12MA-NOTICES.txt`).
- **Unbounded** (The Unbounded Project Authors), SIL Open Font License 1.1: launcher and in-game overlay display type (see `launcher/src/fonts/` and `crates/larp-gpu/src/overlay/fonts/`).
- **VI-Ultrawide** by **outcome**: ultrawide aspect-ratio support (see `licenses/VI-Ultrawide-CREDITS.txt`).
- **VIrage** (`VIrage-bench/VIrage`, GPL-3.0-or-later): headless benchmark harness and flight routes used for Tequila v0.7 performance, streaming, and soak verification.
- **LarpCity** (`gamingwithhomie69/larpcity`), **deebsy**, **SASKOMANDO** & **wh0am-i**: warm pipeline manifest foundation and mod loader support.
- **PadLights** (`WaterFB/PadLights`): light colours of third-party RGB controllers, used with **WaterFB**'s permission and adapted by **Ememas07**.
- **Ememas07**: DualSense light bar and audio port, DualSense speaker over Bluetooth, controller light settings, Photo Mode pictures, Discord Rich Presence, mod loading order.
- **CubanLegend**: FPS caps above 60 without Frame Generation.
- **moistman7**: ultrawide pause map.
- **Katkat95**: shader progress speed and time left, launcher top bar, number fields and French texts.
- **lobomfz** (`VIctory-xmem`): memory utilities.
- **@ddxsuperman**: `LARP_HEAP_DIRECT` direct-heap path.
- **tomk134**: experimental Reflex Frame Warp support.
- **Yol**, **Mj** & **Toxik**: in-game testing of the 0.4.3 T-pose fix.
- **Devcloud**: tracking down the 0.4.3 ASI mod clash.
- **Devcloud**, **saintsrfb**, **Dark**, **Wr250r**, **exotxmarzog** & **Aces**: testing the 0.5.0 builds (stutters, crashes, DLSS 5, Support Bundles).
- **Community testers on Fluxer**: live testing, bug reports, and validation across 6–16 GB+ GPUs.

## The native version (`native/`, `crates/larp-pack`, `crates/larp-archive`)

- **Hustler** by CoinTosser (`git.gtahub.st/skodar/CoinTosser`, GPL-3.0-or-later): the game as a Windows program with its own Direct3D 12 renderer, input, sound and system parts, and the binding planner of its converter.
- **Darner** by TrustNo1 (`git.gtahub.st/TrustNo1/Darner`, v2026.12.23.01, GPL-3.0-or-later): the tools that make the program, the shader pack and the pipeline list from the player's own files, the fallback to the classic version, and most of the settings, DLSS, Ray Reconstruction, neural rendering, frame generation, Reflex, HDR and Frame Warp parts of the native renderer. Imported from the state before `632723e2`; its multiplayer was left out.
- **Tequila v0.7.2** adds to that, all GPL-3.0-or-later: from **Darner** (later commits: anisotropic filtering, writable sRGB views, decal tiles, HDR sharpening, colour temperature, finer textures, neural rendering controls, the list of trophies and when they count, Streamline checks, Radeon and cards without ray tracing, stuck buttons), **Nerr** 7.1 / beef-71 (texture views and panels), **larp-more-better (LMB) v0.9.0** (audio ring, save deadline, phone exposure, vignette, moving objects in ray tracing, loading cap, first-person shortcut, the idea of the Mods page), **ssobii2** (#57), **spidercraft** (#60), **timorjay** (#70), **Stervakim** (#91) and **Ememas07** (#35, #52, #66, #67, #73, #74, #75, #95, #96).
- **LarpSandwich Native** by MochaMishu (`git.gtahub.st/MochaMishu/LarpSandwich_Native`, v0.1.7-beta, GPL-3.0-or-later): the ideas of a list of often drawn pipelines and of keeping the driver's own compile threads on one core, even steps between generated pictures, XeSS frame generation as the native renderer uses it (by way of MrEikka's jaxe), ordinary memory for cards without Resizable BAR, and the form VI-Ultrawide's patches (by outcome) have in `engine/wide.rs`. Each place in the code names it.
- Opus 1.5.2 (`native/third-party/opus-1.5.2`, BSD-3-Clause).
- **jfmmm (`=jF=`)** — JF PC Native Controls `v1.5.3` (`GPL-3.0-or-later`, `https://git.gtahub.st/jfmmm/jf-pc-native-controls`): built-in default on `F5`.
- **Nerr / larp-nerr** (`GPL-3.0-or-later`, `https://git.gtahub.st/Nerr/larp-nerr`): `load_controls` loader adaptation.
