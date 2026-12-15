# CLAUDE.md

## 概要

**Mistilteinn** は、本物の Google Chrome の左側に寄り添うアカウント切り替えバー (Windows 専用)。
タブ、拡張機能 (1Password など)、同期、更新はすべて Chrome に任せ、こちらは左端の細いバーだけを担当する。

v0.3.0 までの独自レンダリングエンジンは別リポジトリ `BrowserEngineTest` (`C:\dev\BrowserEngineTest`) にある。

## 設計の原則

- Chrome を埋め込まない (`SetParent` やオーナー設定、DLL 注入をしない)。外から位置を見て追従するだけ。
- 隠したウィンドウを失わない。隠す前に `recovery.rs` の記録へ書き、終了時と次回起動時に必ず戻す。
- 他プロセスのウィンドウ操作は非同期 (`ShowWindowAsync`, `SWP_ASYNCWINDOWPOS`) で行い、Chrome の応答を待たない。
- Chrome のデータは読むだけ。書き込まない。アカウントの追加と削除は、外から開ける Chrome 自身のアカウント画面 (`chrome://profile-picker`) で行う。

## 構成 (`src/`)

- `accounts.rs` — Chrome の `Local State` からアカウント一覧を読む
- `chrome.rs` — Chrome の場所、プロセス、ウィンドウの識別 (AppUserModelID でアカウントを判別)
- `geometry.rs` — バーの位置、Chrome に空けてもらう幅の計算 (純粋関数)
- `bar.rs` — バーのウィンドウ、追従、切り替え
- `paint.rs` — GDI+ による描画
- `recovery.rs` — 隠したウィンドウの記録
- `settings.rs` — 自分の設定 (アカウントの表示順)。`%LOCALAPPDATA%\Mistilteinn`
- `settings_window.rs` — 設定画面
- `update.rs` — GitHub Releases の確認と自動更新。インストール版だけが裏で取得し、次の起動時か「今すぐ更新」で入れ替える (API の転送は追わない)

## コマンド

```bash
cargo run
cargo test
cargo clippy --all-targets
cargo run --example probe    # Chrome のウィンドウの識別情報を表示
```

配布物は NSIS のインストーラー (`installer/setup.nsi`) だけ。リリースには `target/installer/` の
`Mistilteinn-setup.exe` と `Mistilteinn-setup.exe.sig` を両方ともこの名前のまま、タグ `v<Cargo.toml の版>` で付ける
(自動更新がこの名前を探し、署名が合わないものは拒否する)。
署名の秘密鍵は `%USERPROFILE%\.mistilteinn\update-key.pem`。リポジトリにも GitHub にも置かない。
`installer/update-key.pub` を変えると、インストール済みのものに更新が届かなくなる:

```powershell
.\installer\build.ps1
```

動作確認では普段の Chrome に触れないよう、別のデータフォルダを使う:

```bash
chrome.exe --user-data-dir=C:\path\chrome-test --profile-directory=Default
cargo run -- --user-data-dir=C:\path\chrome-test
```
