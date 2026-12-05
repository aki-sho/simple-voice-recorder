# Microsoft Store listing / ストア掲載原稿

**製品名 / Product name**  
Nexa Simple Recorder

## 日本語

**短い説明**  
マイクの音を WebM・MP3 に録音できる、Windows 向けのボイスレコーダーです。

**説明**  
マイクから録音し、指定したフォルダに保存できます。波形と録音時間を確認しながら録音し、
保存済みの音声をアプリ内で選んで再生できます。ナイトスタジオとブルースタジオの
画面デザインを切り替えられます。録音データは端末内で処理されます。
利用にはマイクと Microsoft Edge WebView2 Runtime が必要です。Windows N での MP3 録音には Media Feature Pack が必要です。

## English

**Short description**  
Record microphone audio to WebM or MP3 on Windows.

**Description**  
Record audio to a folder you choose, with a live waveform and elapsed time.
Select and play saved recordings in the app. Choose between Night Studio and
Blue Studio. Audio is processed locally. A microphone and Microsoft Edge
WebView2 Runtime are required. MP3 recording on Windows N requires the Media Feature Pack.

## 開発者が Partner Center で行う操作

| 順序 | 設定場所と入力内容 |
|---|---|
| 1 | [Microsoft Store 開発者登録](https://storedeveloper.microsoft.com/) から開始。配布が業務・事業に関係する場合は Company、それ以外は該当する Individual を選ぶ。公開発行元名と連絡先を入力し、表示された本人・事業者確認と App Developer Agreement の同意を完了する。 |
| 2 | [Partner Center の Apps & games](https://aka.ms/submitwindowsapp) → 既存製品（Store ID `9N4W8FDJ0RTC`）→ **Product management → Manage app name reservations**。予約名 `Nexa Simple Recorder` が `AppxManifest.xml` の2箇所の表示名と完全に一致することを確認する。 |
| 3 | 製品画面 → **Product management** → **Product identity**。`Package/Identity/Name`、`Package/Identity/Publisher`、`Package/Properties/PublisherDisplayName` を `packaging/AppxManifest.xml` と照合する。Package Family Name と Store ID は `packaging/store-product.json` と照合する。 |
| 4 | 製品画面 → **Product release** → **Start submission** → **Properties**。用途に合う Category を選び、必要に応じて Subcategory を設定する。**Privacy policy URL** に公開した日英ポリシーの HTTPS URL、**Support contact info** に公開用の問い合わせ先を入力する。会社アカウントでは、表示される **Contact details** も記入する。 |
| 5 | **Age ratings** で IARC の質問票に、提出する実際の機能に基づき回答する。**Pricing and availability** で対象市場、Master/Base price に表示される無料または有料の価格、配布方法を確定する。 |
| 6 | **Store listings** の日本語・英語で製品名 `Nexa Simple Recorder` を選び、それぞれの説明と Desktop スクリーンショットを登録する。必要に応じて Store ロゴを追加し、**Additional license terms** に現行 EULA を登録する。公開前に、該当するコード・再構築手順に利用者が到達できる場所も確認する。 |
| 7 | 下記の事前検証を完了してから **Packages** に検証済み `StoreSubmission` の `.msix` をアップロードする。Partner Center に表示されたアーキテクチャとバージョンを確認する。 |
| 8 | **Submission options** → **Notes for certification** にマイク用途、`runFullTrust` の理由、WebView2 Evergreen の前提、録音・保存・再生・復元手順、データ保護の範囲とソース入手経路を記載する。**Publishing hold options** は **Don't publish this submission until I select Publish now** を選ぶ。 |
| 9 | **Application overview** で入力状況を見直し、**Submit for certification** を選ぶ。結果を確認し、指摘があれば修正して再申請する。認証後は公開する意思を確認したうえで **Publish now** を操作する。 |

公開用の日英プライバシーポリシーは `docs/privacy.md` にあります。`packaging/PRIVACY.md` は同梱文書の原稿です。サインインせずに HTTPS で閲覧できることを確認します。ビルド時に `SVR_PRIVACY_CONTACT` に公開用メールアドレスまたは問い合わせページの HTTPS URL、`SVR_PRIVACY_POLICY_URL` に公開したポリシーの HTTPS URL を設定します。ビルドはこの情報を `Licenses.zip` 内の `PRIVACY.md` に反映します。GitHub Actions では各配布用 environment の変数に同名で設定します。

両方の実情報が揃ってから `./scripts/build-release.ps1 -StoreMsix` で再生成します。空欄のまま構造検証を行う場合は `-StoreMsix -PrivacyPreview` を使います。ファイル名に `PrivacyPreview` が入り、正式提出用の `-RequireStoreSubmission` 検証は通りません。照合後、Partner Center の **Properties → Privacy policy URL** に同じ URL を登録します。

正式な製品情報は `packaging/AppxManifest.xml` と `packaging/store-product.json` に設定済みです。Partner Center の画面と照合してから `./scripts/build-release.ps1 -StoreMsix` を実行し、出力フォルダを `./scripts/verify-release.ps1 -Directory <出力フォルダ> -RequireStoreSubmission` で検証します。未コミットの作業ツリーから提出候補を生成するときは `-FromWorkingTree` を明示します。SHA-256 とビルド記録を保管します。

## 申請前の判定

- Store ポリシー 7.20（2026 年 10 月 22 日発効）10.5.4 の正式条文は「If your product collects, stores or transmits Personal Information, it must do so securely, by using modern cryptography methods.」です。MSIX が管理する録音・設定等の保存には Windows のユーザー単位 DPAPI を使います。SHA-256 は破損検出と配布検証に使います。
- 利用者が明示的に指定した保存先には相互運用できる標準 MP3・WebM を出力します。10.5.4 に照らし、標準形式での出力と利用者が指定したネットワーク・同期先の扱いを審査メモに説明し、必要に応じて提出前に Partner Center のサポートへ照会します。
- MP3 は Windows Media Foundation を使用します。`Licenses.zip` は第三者のライセンスと MPL-2.0 対象部品のソース入手先を含みます。既公開 MIT 版の許諾は継続します。Windows N で MP3 を使用する際は Media Feature Pack が必要なことを認証メモに記載します。
- 隔離した Windows 環境でパッケージ化された状態を確認し、WACK レポートを保管します。操作手順は `packaging/MSIX.md` にあります。Microsoft による署名・認証は Partner Center の結果で確認します。
- RustSec はロックファイル内の `chrono 0.4.45` に保守終了の警告を出します（RUSTSEC-2026-0543）。Windows x64 の対象依存ツリーに含まれないことを確認済みです。依存バージョンは据え置き、上流の変更と次回の依存更新時に再確認します。

ストア素材は `docs/images/store/` に日英・両テーマの 1440 × 900 PNG を用意しています。
再生成には `node tests/windows-headless.cjs --screenshots-only` を実行します。画面には架空の録音一覧とテスト用保存先を使用します。

最新の Store ポリシーと SDK の手順に基づき、隔離済み VM でインストールからアンインストールまで確認します。
提出用 MSIX は Microsoft の認証後に署名されます。署名済みパッケージの確認方法は配布手順を参照してください。

[App Developer Agreement](https://go.microsoft.com/fwlink/?linkid=528905)  
[Microsoft Store ポリシー](https://learn.microsoft.com/windows/apps/publish/store-policies)  
[開発者アカウントの登録](https://learn.microsoft.com/windows/apps/publish/partner-center/open-a-developer-account)  
[製品 ID の確認](https://learn.microsoft.com/windows/apps/publish/view-app-identity-details)  
[申請項目の公式手順](https://learn.microsoft.com/windows/apps/publish/publish-your-app/msix/create-app-submission)  
[手動公開と認証メモ](https://learn.microsoft.com/windows/apps/publish/publish-your-app/msix/manage-submission-options)  
[MSIX 公開前チェックリスト](https://learn.microsoft.com/windows/apps/publish/store-readiness-checklist)  
[Windows App Certification Kit](https://learn.microsoft.com/windows/apps/publish/windows-app-certification-kit)

[Store スクリーンショットの要件](https://learn.microsoft.com/windows/apps/publish/publish-your-app/screenshots-and-images)
