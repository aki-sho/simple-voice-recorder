# Third-party notices

The applicable third-party licenses govern their respective components. The
release license archive contains `Rust-Licenses.html` with Rust license texts
and notices, and `Rust-dependencies.json` and `npm-dependencies.json` with the
resolved dependency versions. `MPL-Source.txt` lists the exact downloadable
source archives for unmodified MPL-2.0 dependencies. The corresponding source
is available under the MPL-2.0 terms. See the [Mozilla Public License](https://www.mozilla.org/MPL/2.0/).

The application calls the Windows Media Foundation MP3 encoder supplied by
Windows. The encoder and the Media Feature Pack are provided by Microsoft.
Microsoft Edge WebView2 is a system runtime. The installer can download its
bootstrapper. The application distribution includes the Tauri npm build tool
license notices (MIT and Apache-2.0).

The installer uses NSIS 3.13 and nsis-tauri-utils 0.6.1. The archive includes
the NSIS and NSISdl notices and both licenses for the Tauri NSIS plugin.
The original installer tool source is available from [NSIS 3.13 source](https://sourceforge.net/projects/nsis/files/NSIS%203/3.13/nsis-3.13-src.tar.bz2/download).
See [NSIS licensing](https://nsis.sourceforge.io/License) and the [nsis-tauri-utils source and licenses](https://github.com/tauri-apps/nsis-tauri-utils).
The [Tauri 2.13.0 installer template](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.13.0/crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi)
is adapted to preserve the existing Windows installation registry keys. It is
available under the MIT or Apache-2.0 license included for Tauri.

The application code owned by the developer is licensed under the supplied
`LICENSE` and `EULA.txt`. Previously published MIT copies retain their original
grant, reproduced in `LICENSE-v1.0.2-MIT.txt`.
