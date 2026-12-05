# Nexa Simple Recorder プライバシーポリシー / Privacy Policy

Nexa Simple Recorder（旧称 Simple Voice Recorder）は、七海エイジが提供する、Windows 向けの録音・再生アプリです。

Nexa Simple Recorder (formerly Simple Voice Recorder) is a Windows app for recording and playing audio, provided by 七海エイジ.

## 取り扱う情報 / Information handled

利用者が録音を開始し、Windows がマイクの利用を許可したときに、録音のためにマイク入力を取得します。音声の処理と再生は PC 内で行います。アプリは、アカウント登録や利用状況の分析を行いません。マイク入力、録音ファイル、設定を開発者または第三者のサーバーに送信しません。

Windows インストーラーは、必要に応じて Microsoft Edge WebView2 を取得します。Windows、Microsoft Store、WebView2 には、各サービスのプライバシー条件が適用されます。同期フォルダやネットワークフォルダを保存先に選ぶと、そのサービスやサーバーが録音ファイルを扱う場合があります。

The app captures microphone input for recording when you start a recording and Windows grants microphone access. Processing and playback take place on your PC. The app does not require an account or collect usage analytics. It does not send microphone input, recordings, or settings to the developer or to third-party servers.

The Windows installer may download Microsoft Edge WebView2 when needed. Windows, Microsoft Store, and WebView2 are subject to their respective privacy terms. If you choose a synced or network folder for recordings, its service or server may handle the files.

## 保存と削除 / Saving and deleting

録音は、利用者が指定したフォルダに標準の MP3 または WebM として保存されます。他のアプリで開いたり共有したりできるよう、保存した音声ファイルにアプリ独自の暗号化は施しません。アクセスは Windows アカウントと保存先の権限に従います。

設定、WebView2 のローカルデータ、該当する版の復元データと録音所有記録は PC 内に保存します。インストーラー版のアプリデータは `%APPDATA%\Simple Voice Recorder`、ポータブル版は EXE の隣の `Simple-Voice-Recorder-PortableData`、MSIX 版は Windows が管理するアプリデータ領域に保存されます。設定バックアップに以前の保存先が含まれることがあります。

録音を削除するには、アプリの録音一覧で削除可能な録音を選ぶか、エクスプローラーで保存先から削除してください。復元画面が表示された場合は、「録音を破棄」で未保存の録音を削除できます。アプリデータを削除するときは、必要な録音と設定を保全し、アプリを終了してから保存領域を削除してください。MSIX をアンインストールすると Windows がアプリデータを削除することがあるため、保持するデータは先にパッケージ外に保存してください。

The app saves recordings as standard MP3 or WebM files to the folder you choose. The app applies no additional encryption to those files so that you can open or share them with other applications. Access depends on your Windows account and the destination folder's permissions.

Settings, local WebView2 data, and, where supported, recovery data and recording ownership receipts are stored on your PC. The installer edition uses `%APPDATA%\Simple Voice Recorder`; the portable edition uses `Simple-Voice-Recorder-PortableData` beside the executable; and the MSIX edition uses a Windows-managed app-data location. Settings backups can include a previously selected destination folder.

You can delete eligible recordings from the app's recording list or delete saved files from their folder in File Explorer. When offered a recovered recording, use **Discard recording** to delete the unsaved audio. To remove app data, keep a copy of any recordings and settings you need, close the app, and delete its app-data folder. Windows may remove app data when an MSIX is uninstalled. Save any data you want to retain outside the package first.

## データの保護 / Data protection

MSIX 版では、新しい未保存録音、復元情報、設定と設定バックアップ、新しい録音所有記録を、現在の Windows アカウントにひも付く Windows Data Protection API（DPAPI）で保護します。以前の設定は読み込み時に移行されます。復号に失敗した元データは保持されます。アカウントや端末を変更した場合、またはユーザープロファイルを失った場合は、保護されたデータを開けないことがあります。

復元をサポートする版では、保存が中断されても確認済みの未保存データを保持し、再保存や破棄を選べます。保存確定の途中で中断した場合は、次回起動時に保存先を照合してから、復元データの削除や再保存を行います。

The MSIX edition protects new unsaved recordings, recovery checkpoints, settings and their backups, and new recording ownership receipts with Windows Data Protection API (DPAPI) under the current Windows account. Existing settings are migrated when read. If decryption fails, the original data is retained. Changing accounts or computers, or losing the Windows user profile, can make protected data inaccessible.

Editions with recovery support retain verified unsaved data when saving is interrupted so that you can retry or discard it. If the app stops while committing a save, it checks the destination on restart before clearing recovery data or allowing another save.

## 問い合わせに関する注意 / Before contacting us

プライバシーや情報の取り扱いに関するお問い合わせは、下記の GitHub Issues で受け付けます。投稿内容は公開されます。録音・音声ファイル、個人情報、機密情報を投稿しないでください。アプリの版や、個人を特定できない形での状況説明だけを記載してください。

For questions about privacy or data handling, use the GitHub Issues link below. Issues are public. Please do not post recordings, audio files, personal information, or confidential information. Include only details such as the app version and a description that does not identify anyone.

## Privacy contact / 個人情報に関する問い合わせ先

https://github.com/aki-sho/simple-voice-recorder/issues

## Published policy / 公開 URL

https://github.com/aki-sho/simple-voice-recorder/blob/main/docs/privacy.md
