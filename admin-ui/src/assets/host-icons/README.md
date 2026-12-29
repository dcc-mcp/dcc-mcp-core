# Application icons in the Gateway Admin UI

Skills, Instances and Marketplace identify hosts with local product marks.
Explicit skill and package artwork takes precedence. A missing host mark
falls back to the themed Studio adapter artwork, then the generic puzzle
icon. Host icon lookup does not contact external services.

Name files after the canonical host ID used by `resolveHostIcon`. A
`-dark` suffix selects the high-contrast variant for dark backgrounds.
Both variants must remain readable at 18 px. Keep SVGs self-contained,
without scripts, external references or fonts.

These third-party marks identify the applications. Their respective owners
retain their rights. Their appearance implies no affiliation or endorsement.
See [third-party notices](../../../../THIRD_PARTY_NOTICES.txt) for attribution.

## Upstream assets

| Collection | Local IDs and upstream names | Packaging |
| --- | --- | --- |
| [Devicon](https://github.com/devicons/devicon/tree/32fe1d3b3f36ad11f90ab94f7db59738139c2bf6/icons) · MIT | 3dsmax (threedsmax), figma, gimp, godot, illustrator, inkscape, photoshop, python | Original SVGs from `<name>/<name>-original.svg` |
| [Dashboard Icons](https://github.com/homarr-labs/dashboard-icons/tree/a3b1928ca23eb004d33577c7473474aeb0d58bef/svg) · Apache-2.0 | blender, capcut (cap-cut), comfyui, epic (epic-games), excel (microsoft-excel), freecad, maya (autodesk-maya), powerpoint (microsoft-powerpoint), unity, unreal (unreal-engine), word (microsoft-word) | SVGs with upstream dark variants for capcut, unity and unreal. The light Epic Games mark is used on dark backgrounds. |
| [Simple Icons](https://github.com/simple-icons/simple-icons/tree/bdb4f106a53f2468024038146b41b590200caa87/icons) · CC0-1.0 | autocad, houdini, kdenlive, krita, obs (obsstudio), openscad, roblox (robloxstudio), sketchup, wwise | SVG paths with [catalog colors](https://github.com/simple-icons/simple-icons/blob/bdb4f106a53f2468024038146b41b590200caa87/data/simple-icons.json). White variants for obs, sketchup and wwise on dark backgrounds. |
| [AYON Applications](https://github.com/ynput/ayon-applications/tree/fd7751051e64b97c15917d7ba8fc8b7a7d65bf94/public/icons) · Apache-2.0 | aftereffects, c4d (cinema4d), katana, marmoset, marvelousdesigner, mobu (motionbuilder), nuke, premiere, shotgrid, speedtree, substance3d_designer (substancedesigner), substance3d_painter (substancepainter), zbrush | PNGs resized to 96 × 96 and encoded as lossless WebP |
| [Material Maker](https://github.com/RodZill4/material-maker/blob/bc8ed144edba4229d50913ad485664b7bc40b6af/icon.png) · MIT | material-maker | PNG resized to 96 × 96 and encoded as lossless WebP |
| [RenderDoc](https://github.com/baldurk/renderdoc/blob/0fbee98867bedfbbbd3d451ffce58f7d9547fc34/qrenderdoc/Resources/logo.svg) · MIT | renderdoc | Added a 1024 × 1024 viewBox to the SVG |
| [Tracy Profiler](https://github.com/wolfpld/tracy/blob/de70b3704b33e69b409754593b28ff1f61ab0c45/icon/icon.svg) · BSD-3-Clause | tracy | Original SVG |
| [Adobe Substance 3D Assets](https://substance3d.adobe.com/assets/) | substance | Original [32 px site icon](https://source-prod.ethos551-prod-va6.ethos.adobe.net/assets/favicon-32x32.png) for the generic Substance family identifier. Designer and Painter retain their individual marks. |
| [Foundry Mari](https://www.foundry.com/products/mari) | mari | The symbol from the [product lockup](https://www.foundry.com/sites/default/files/product-logos/website_productpages-logos_MARI_white_0.svg) uses the first 15 paths in a 44 × 45 viewBox. Original white for dark backgrounds, dark fill for light backgrounds. |

The WebP imports use Sharp 0.34.5 with `resize(96, 96).webp({ lossless: true, effort: 6 })`.
This is a one-time asset preparation step. The Admin UI has no dependency on Sharp.
