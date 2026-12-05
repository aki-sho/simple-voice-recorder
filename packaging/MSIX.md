# MSIX packaging and Windows certification

Use Windows x64, WebView2 Evergreen, the MSVC Rust toolchain, PowerShell 7,
and the Windows SDK packaging tools, and 7-Zip to inspect the NSIS installer. Run `npm ci --ignore-scripts` and install
`cargo-about --version 0.9.3 --features cli --locked` with `cargo install`.

- `./scripts/build-release.ps1 -TestMsix` generates an unsigned package with
  an explicit local test identity under `dist-unsigned`. Never submit it to the Store.
  The app uses the same `store-data` feature as the Store submission.
- Confirm `packaging/AppxManifest.xml` and `packaging/store-product.json` match
  the Product identity page in Partner Center.
  Confirm `Nexa Simple Recorder` is reserved for the existing product under
  **Product management → Manage app name reservations**. Both manifest display
  names must exactly match that reservation, including capitalization and spaces.
  Set `SVR_PRIVACY_CONTACT` to the public privacy email address or HTTPS contact
  page and `SVR_PRIVACY_POLICY_URL` to the published HTTPS policy URL. The build
  writes both into `Licenses.zip/PRIVACY.md`. Use `-PrivacyPreview` for a Store
  validation package while those details are pending. Omit the switch and rebuild
  once they are ready. The formal submission verifier rejects preview packages.
  `./scripts/build-release.ps1 -StoreMsix` builds the unsigned submission MSIX,
  its license archive and checksums. This route uses Microsoft Store signing
  after certification. Verify the submission with
  `./scripts/verify-release.ps1 -Directory <directory> -RequireStoreSubmission`.
  The verifier reads the package family name through the Windows Appx Packaging API.
  Use `-FromWorkingTree` to explicitly build a submission candidate from uncommitted
  sources. Retain its build record and source hashes with the candidate.
  The rename keeps the installed executable name, data directories, DPAPI
  purposes, and package IDs. The NSIS template preserves the existing uninstall
  and install-location registry keys so updates use the registered installation.
  Once a matching Microsoft-signed MSIX is available, use
  `./scripts/verify-release.ps1 -Directory <directory> -StoreSignedMsix <signed-msix>`.
- In a disposable Windows test VM, create a self-signed code-signing certificate
  in `Cert:\CurrentUser\My` with Subject `CN=Simple Voice Recorder Local Test`.
  The VM administrator can import its public certificate into
  `Cert:\LocalMachine\TrustedPeople`. Run
  `./scripts/sign-local-msix.ps1 -Directory <unsigned-directory> -TestThumbprint <thumbprint> -Output <name>-local-signed.msix`.
  The output is separate from the verified unsigned artifacts. See the isolated
  acceptance procedure below for installation and removal.
- For WACK, open an elevated shell in the test VM's active user session and
  run `appcert.exe reset`, followed by
  `appcert.exe test -appxpackagepath <package> -reportoutputpath <report.xml>`.
  Review the report and compare the submission against the Partner Center identity.

This packaged Win32 app uses `runFullTrust` to launch Tauri and declares
the microphone capability. The target is Windows Desktop build 19041 or later.
MSIX does not install WebView2. Check the Evergreen runtime prerequisite during
certification and verify app behavior on an image without the runtime.
MP3 uses 48 kHz mono at 128 kbps through Windows Media Foundation. In a Windows N
test VM, verify that the app starts without Media Feature Pack, shows the MP3
availability error, and can record WebM with a functioning WebView2 runtime.
Install the optional feature through Windows Settings and restart the VM to
repeat MP3 capture and playback.

The MSIX profile uses Windows user-scoped DPAPI for unsaved audio, checkpoints,
settings and new ownership receipts. This applies to app-managed data. A save
to the chosen folder creates a standard MP3 or WebM file. During the copy,
Windows is instructed to delete the staging file if the process terminates.
A destination that refuses the required delete-on-close staging returns a save
error and leaves the pending recording available for retry.

# Direct Windows distribution

For OV signing, provision an eligible CA code-signing certificate in
`Cert:\CurrentUser\My` on a trusted build machine. Keep the private key on
the token or hardware-backed signing provider. Configure
`SVR_SIGNING_THUMBPRINT` and the CA's RFC 3161 `SVR_TIMESTAMP_URL`. Run
`./scripts/build-release.ps1 -Mode OV` from a clean checkout.
The script verifies trust, the configured signer and timestamp before creating
the ZIP and SHA-256 manifests. SmartScreen reputation can still take time
to establish. Publish through the Store or a stable HTTPS download location
with the same publisher identity.

# Isolated Windows acceptance tests

Use a fresh VM or a snapshot containing test data only. These actions use the
Windows desktop, package deployment, or an administrator shell and are intended
for the person who controls that test machine.

1. For the installer, install the published v1.0.2 setup on the test VM.
   Select a test folder outside the installation and app-data directories.
   Save both formats, record the SHA-256 of both files, and note the selected
   format and folder. Close the application.
2. Install the new setup over v1.0.2. Open it and check both settings, the
   hashes of the old files, and playback of both files. Create a recording in
   v1.0.3, then uninstall using Windows Installed apps. Keep the app-data
   removal option cleared where offered. Check the test folder and app data,
   reinstall, and verify the new recording and settings again. Repeat on a
   separate snapshot for a fresh install. Record the installer identity and
   exit status.
3. Extract the portable ZIP into a writable test folder. Run its EXE, record
   and play both formats, then close and reopen it. Repeat with the standalone
   EXE in a second folder. To exercise an update, replace a v1.0.2 portable
   executable after closing it, while retaining
   `Simple-Voice-Recorder-PortableData`. Compare settings and original
   recording SHA-256 hashes. Inspect the new app's license export.
4. In the MSIX test VM, run
   `Add-AppxPackage -Path <name>-local-signed.msix` and launch the app from
   Start. Check WebM and MP3 recording, saving and playback, app-local
   settings, and license export. Verify an update with the same test identity
   and certificate and a higher package version before removing the package.
   Uninstall the package with `Get-AppxPackage -Name SimpleVoiceRecorder.LocalTest |
   Remove-AppxPackage` and check the independently chosen recordings folder.
   Copy any test data needed from the package's own app-data location before
   uninstallation.
5. In the VM, test 100%, 150% and 200% display scaling, both themes and
   languages, keyboard-only operation, and a Windows screen reader. Exercise
   denied microphone permission and simulated device removal. Run a long
   capture and separately test quota exhaustion on a disposable virtual disk.
   Verify that rejected or interrupted writes preserve the last checkpoint.
   Record both formats with a real microphone and force-terminate the recorder
   from Task Manager during capture or export. Restart under the same Windows
   user, recover to a writable folder, and play the results. Verify that no
   partial recording appears in the destination. Test a constrained volume for
   both a checkpoint write and an export. Check MP3 and WebM exports in a
   second player and confirm that a DPAPI-protected settings backup restores.
6. Use WACK on the signed MSIX in the elevated active session. Keep the report
   and repeat for the matching delivery configuration when available.

For GitHub Actions, configure the `store-packaging` environment variables or
a dedicated `svr-ov-signing` Windows runner and the `windows-ov-signing`
environment. Keep the OV runner restricted to approved signing workflows.
The workflow uploads build artifacts for review. On the first authorized
push or PR, check validation, dependency audit, headless smoke, and package
verification logs. Download the test artifact and re-run the verifier before
using it in the test VM. Run the manual Store and OV jobs after the developer
supplies the relevant environment configuration. Require successful validation
and confirm the artifact's commit and distribution profile before distribution.

[Microsoft Store MSIX package requirements](https://learn.microsoft.com/windows/apps/publish/publish-your-app/package-version-numbering)  
[Signing MSIX packages](https://learn.microsoft.com/windows/msix/package/signing-package-overview)  
[Windows App Certification Kit](https://learn.microsoft.com/windows/uwp/debug-test-perf/windows-app-certification-kit)
