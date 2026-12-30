# DukkanGames Port · Sunlight and shadow hotfix

**DukkanGames Port** fixes the flickering black squares that could appear across sunlit railings, docks and trees on top of the [VODKA v0.7.0](https://github.com/skuza-oss/vodka/releases/tag/v0.7.0) engine and keeps signed Ed25519 updates.

## Visual hotfix

- Restored natural sunlight and shadows on the affected surfaces. The black squares were gone in our waterfront retest at native 3840 × 2160 with hardware ray tracing on, upscaling off and frame generation off.
- Improved shader handling when cache writes fail and preloaded additional graphics pipelines to reduce first-use stalls.
- Validated 25,753 translated shaders. All 94 active replacement shaders loaded successfully.

## Optional music

**PC Setup → Spotify Radio → View on GitHub** opens [LARP-SpotifyRadio v2.0.1 by alexguale0508](https://github.com/alexguale0508/LARP-SpotifyRadio/releases/tag/v2.0.1). This third-party project supports Spotify desktop, YouTube Music via YTMDesktop and local music. Installation is separate and optional.

## Get DukkanGames Port

Already installed? Choose **Check updates** in the launcher, then **Update & Restart**. Allow time for shader preparation on the first launch.

**[Download for Windows x64](https://github.com/Lhbsh12/dukkangames-port/releases/latest/download/dukkangames-port-win64.zip)** · [Full source](https://github.com/Lhbsh12/dukkangames-port/releases/latest/download/dukkangames-port-source.zip) · [Signed checksums](https://github.com/Lhbsh12/dukkangames-port/releases/latest/download/SHA256SUMS.txt)

Maintained by [Dukkan Games](https://dukkangames.com). Credit goes to [@frizzynero on X](https://x.com/frizzynero), Skuza, and Vodka for the foundation.
