<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="128" alt="Nexa Simple Recorder icon">
</p>

<h1 align="center">Nexa Simple Recorder</h1>

<p align="center">
  録る、聴く、残す。Windowsで軽快に使えるシンプルなボイスレコーダー。
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-v1.0.3-2563eb" alt="Version v1.0.3">
  <img src="https://img.shields.io/badge/platform-Windows%2010%20%2F%2011-0078d4?logo=windows11&logoColor=white" alt="Windows 10 / 11">
  <img src="https://img.shields.io/badge/Tauri-2.x-24c8db?logo=tauri&logoColor=white" alt="Tauri 2.x">
  <img src="https://img.shields.io/badge/license-commercial-2563eb" alt="Commercial license">
</p>

<p align="center">
  <a href="https://github.com/aki-sho/simple-voice-recorder/releases/tag/v1.0.3"><strong>v1.0.3 のソースと更新内容</strong></a>
  ・
  <a href="#主な機能">主な機能</a>
  ・
  <a href="#開発環境での起動">開発者向け情報</a>
</p>

## アプリ画面

初期表示はナイトスタジオです。画面右上のボタンでブルースタジオに切り替えられます。

![Nexa Simple Recorder のナイトスタジオ](docs/images/store/store-ja-night.png)

<details>
<summary>ブルースタジオの画面</summary>

![Nexa Simple Recorder のブルースタジオ](docs/images/store/store-ja-blue.png)

</details>

## 概要

Nexa Simple Recorder（旧称 Simple Voice Recorder）は、Tauri と HTML/CSS/JavaScript で作られた Windows 向けの
軽量ボイスレコーダーです。録音、保存、再生、削除をオフラインで行えます。
常駐処理、スタートアップ登録、レジストリ利用は行いません。

v1.0.3 のソースコードと変更内容を公開しています。以下は公開済み v1.0.2 の Windows 配布ファイルです。

## ダウンロード

| 用途 | ファイル |
| --- | --- |
| 通常インストール（おすすめ） | [`Simple-Voice-Recorder-Setup-1.0.2.exe`](https://github.com/aki-sho/simple-voice-recorder/releases/download/v1.0.2/Simple-Voice-Recorder-Setup-1.0.2.exe) |
| インストール不要 | [`Simple-Voice-Recorder-Portable-1.0.2.zip`](https://github.com/aki-sho/simple-voice-recorder/releases/download/v1.0.2/Simple-Voice-Recorder-Portable-1.0.2.zip) |
| 単体ポータブルEXE | [`Simple-Voice-Recorder-Portable-1.0.2.exe`](https://github.com/aki-sho/simple-voice-recorder/releases/download/v1.0.2/Simple-Voice-Recorder-Portable-1.0.2.exe) |

初めて使う場合はインストール版、USBメモリや任意のフォルダから使う場合は
ポータブルZIPを選んでください。各ファイルのSHA-256はReleaseに添付しています。

## 主な機能

- マイク録音の開始・停止
- 録音状態、録音時間、マイク入力波形の表示
- ナイトスタジオとブルースタジオの切り替えと設定保持
- 録音中の開始ボタン無効化、待機中の停止ボタン無効化
- 録音ファイルの保存先フォルダ選択と設定保持
- 既定の保存形式の選択と設定保持
- 日時を使ったファイル名の自動生成
- 保存済み録音の一覧表示
- 再生、一時停止、停止、再生位置変更
- この版で保存した録音の確認ダイアログ付き削除。外部・旧版の音声も再生可能
- 保存先消失時、マイク拒否時、マイク未接続時のエラー表示
- 保存失敗時の録音保持と再保存・明示的な破棄
- 録音データの分割一時保存と、再生時の範囲読み込み
- 同名ファイルの上書き防止と、書き込み完了後のファイル確定

## 対応する音声形式

- WebM: WebView2の`MediaRecorder`が対応する環境ではOpus音声
- MP3: 128 kbps、モノラル

ファイル名の例:

```text
recording_2026-06-13_153000_123.webm
recording_2026-06-13_153000_123.mp3
```

## 録音ファイルの保存場所

録音ファイルは、アプリの「保存先を選択」でユーザーが指定したフォルダへ
保存されます。保存先が未設定の場合は、録音停止時にフォルダ選択画面を
表示します。

保存に失敗した場合やフォルダ選択をキャンセルした場合は、録音を保持します。
保存先や空き容量を確認して「再保存」を押してください。未保存の録音がある間は
次の録音を開始できません。「録音を破棄」で削除することもできます。
同名ファイルが存在する場合は連番を付け、既存ファイルを上書きしません。

録音中は設定フォルダ内の一時ファイルに分割して書き込み、確定済みの範囲を記録します。
終了・異常終了後の起動時に、未保存録音の保存または破棄を選べます。破損した録音の元ファイルも確認できます。
録音1件の上限は1 GiBです。一時保存の待機量が8 MiBに達した場合も、
録音を停止して保存を試みます。保存時は一時保存先と保存先の両方に
録音サイズ分の空き容量が必要です。

## 設定とデータの保存場所

インストール版:

```text
%APPDATA%\Simple Voice Recorder\
├─ settings.json
└─ WebView\
```

ポータブル版:

```text
<ポータブルEXEのフォルダ>\Simple-Voice-Recorder-PortableData\
├─ settings.json
└─ WebView\
```

`settings.json` には録音の保存先と既定の形式を保存します。破損時は元ファイルを退避し、バックアップまたは初期設定に復旧します。
ポータブル版の設定場所はEXE名ではなく、専用ビルドのコンパイル設定で
決まります。v0.1.0のEXE横にある`data\settings.json`は、初回起動時に
新しいポータブル設定フォルダへ移行されます。

## 必要な動作環境

- Windows 10 / 11（64ビット）
- マイク
- Microsoft Edge WebView2 Runtime

ポータブル版はWebView2 Runtimeを同梱しません。インストール版は、
WebView2がない場合にEvergreen Bootstrapperをダウンロードできます。

## 開発環境での起動

開発に必要なもの:

- Node.js 20以降とnpm
- Rust 1.92 以降（MSVC toolchain）
- Microsoft C++ Build Tools
- Microsoft Edge WebView2 Runtime

依存パッケージをインストールして起動します。

```powershell
npm ci --ignore-scripts
npm run dev
```

回帰テスト:

```powershell
npm test
cargo test --manifest-path src-tauri/Cargo.toml --lib
```

ポータブルモードの設定場所を確認する場合:

```powershell
npm run portable:dev
```

フロントエンドは`src`の静的ファイルを直接読み込むため、Viteなどの
追加ビルドツールは使用しません。

## Windows向けビルド

通常のTauriビルド:

```powershell
npm run build
```

従来どおり、次のコマンドでも同じTauriビルドを実行できます。

```powershell
npm run tauri build
```

主な生成場所:

```text
src-tauri\target\release\simple-voice-recorder.exe
src-tauri\target\release\bundle\nsis\*.exe
```

未署名のテスト用セットアップ EXE、ポータブル EXE・ZIP、ローカルテスト MSIX、
ライセンス文書と SHA-256 を作るには PowerShell 7 と Windows SDK を使用します。

```powershell
cargo install cargo-about --version 0.9.3 --features cli --locked
npm run release:windows -- -TestMsix
npm run verify:release
```

テスト成果物は `dist-unsigned` のビルド別フォルダに出力されます。
`release-build.json` にベースコミット、作業ツリーの状態、ソースと成果物のハッシュを記録します。
OV 署名、Store 提出用 MSIX、WACK の手順は [配布ガイド](packaging/MSIX.md) を参照してください。

## 注意点

- マイク利用時にWindowsの許可確認が表示される場合があります。
- Windowsのマイク設定でデスクトップアプリの利用が無効の場合は録音できません。
- 録音中・未保存の録音がある状態で終了しようとすると確認を表示します。
  次回起動時に、確定済みデータを検査します。異常終了時は末尾が失われる場合があります。
- 保存先フォルダを移動または削除した場合は、保存先を選び直してください。
- 設定が読み込めない場合は「一覧を更新」で再試行できます。復元可能な未保存録音は、設定ファイルを変更せずに選んだフォルダへ保存できます。
- ポータブル版は書き込み可能なフォルダへ置いてください。
- 未署名のテストビルドでは、SmartScreen が警告を表示する場合があります。
- MP3 録音は Windows Media Foundation を使用します。Windows 10 N は「設定 → アプリ →
  アプリと機能 → オプション機能 → 機能の追加」、Windows 11 N は「設定 → オプション機能」
  から Media Feature Pack を追加し、再起動します。追加できない場合は WebM を選べます。
  [Microsoft の Windows N 向け手順](https://support.microsoft.com/en-us/windows/experience/platform-variants/media-feature-pack-for-windows-n)

## ライセンス

v1.0.3 以降の開発者所有部分には [独自商用ライセンス](LICENSE) と [EULA](EULA.txt) が適用されます。
公開済み MIT 版の権利は [当時のライセンス](docs/LICENSE-v1.0.2-MIT.txt) のとおりです。
[プライバシーポリシー](docs/privacy.md) と [Store 掲載原稿](docs/STORE.md) も参照できます。
正式配布用には公開問い合わせ先とプライバシーポリシーの HTTPS URL を設定します。操作手順は [Store 公開準備](docs/STORE.md) にあります。

第三者ライブラリと各ライセンスは
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)を参照してください。
MP3 は Windows の Media Foundation で 48 kHz・128 kbps・モノラルにエンコードします。

## GitHub Release

Project: https://github.com/aki-sho/simple-voice-recorder

Release tag: `v1.0.2`
