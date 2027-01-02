# リリース手順

リリースは2系統ある。

- 正式版（`vX.Y.Z`）: `main` で release-plz が自動化する。設定は `release-plz.toml`、
  動作は `.github/workflows/release-plz.yml`。
- プレリリース（`vX.Y.Z-<pre>`、例 `v0.26.0-alpha.1`）: タグを手で打つと
  `.github/workflows/prerelease.yml` が動く。

どちらも配布物は `emela` バイナリの tarball
`emela-<tag>-<target>.tar.gz`（`x86_64-unknown-linux-gnu` と `aarch64-apple-darwin`）
と、Windows 向けの zip `emela-<tag>-x86_64-pc-windows-msvc.zip`（中身は `emela.exe`）。
`install.sh` は tarball の名前を引く。Windows 向けのインストーラはまだない。

Release には、配布物の SHA-256 を並べた `SHA256SUMS` も載せる。`install.sh` は展開の前に照合し、
合わないときと `SHA256SUMS` がないときは入れずに止まる。`SHA256SUMS` のない v0.29.2 以前だけは、
警告を出して検証せずに入れる。

配布物には、中に入っている第三者のコードのライセンスも入れる。`scripts/third-party-licenses.py` が、
その target で実際に入る crate を調べて `THIRD-PARTY-LICENSES.txt` に集め、Rust の標準ライブラリの表示を
toolchain から `COPYRIGHT-RUST-LIBRARY.html` に写す。使ってよいライセンスは、スクリプトの `ACCEPTED` に
並べてある。そこにあるものを 1 つも選べない crate や、Apache-2.0 を選べないのにライセンスのファイルが
ない crate を足すと、CI の lint が落ちる。`ACCEPTED` に加えるのは、そのライセンスが求めることをこの表示で
満たせるかを確かめてからにする。
コンパイラに第三者のファイルを埋め込むときは、そのファイルを crate のディレクトリの中に置き、隣に
`LICENSE` を置く。これも `THIRD-PARTY-LICENSES.txt` に入る。

VSCode 拡張（`editors/vscode`）は別に出す。下の「VSCode 拡張」を見る。

## 正式版（release-plz）

### セットアップ（初回のみ）

`release-plz.yml` の `release-plz-pr` と `pin-nix` は GitHub App のトークンで PR を開く。
GITHUB_TOKEN で開いた PR では CI が動かず、merge queue に入れないため。

1. GitHub App を作る（Settings → Developer settings → GitHub Apps → New）。
   - Repository permissions で **Contents: Read and write** と **Pull requests: Read and write** を付与する。
   - Webhook は無効でよい。
2. App の設定画面で **Private key** を生成し（Generate a private key）、
   ダウンロードした `.pem` を控える。**App ID** もメモする。
3. App をこのリポジトリに Install する（Install App）。
4. environment `emela-bot` に Secret を2つ登録する
   （Settings → Environments → emela-bot → Add environment secret）。この environment は
   `main` だけを通すので、鍵を使えるのは `main` に入った workflow に限られる。リポジトリの
   Secret には置かない（どのブランチの workflow からも読める）。
   - `APP_ID`: App ID
   - `APP_PRIVATE_KEY`: `.pem` の中身を `-----BEGIN` から `-----END` まで
     そのまま貼る。

### 手順（毎回）

1. `main` にマージする。コミット/PR タイトルは conventional commits
   （`feat:` `fix:` など）に従う。次バージョンはこの履歴から決まる
   （0.y 系では `feat!:` `fix!:` など破壊的な変更→minor、それ以外の `feat:` `fix:` `perf:`→patch）。
   どれが破壊的かは下の「バージョンの意味」で決める。
2. `main` への push で release-plz が `release/vX.Y.Z` PR を自動で開く。
   中身は Cargo.toml/Cargo.lock の bump と CHANGELOG の追記。内容を確認する。
3. `main` の最新のコミットで macOS のテストが通っていることを確かめる。merge queue では走らず、
   `macos.yml` が3時間ごとに `main` で走らせている。まだなら
   `gh workflow run macos.yml --ref main` で走らせる。
4. その `release/vX.Y.Z` PR をマージする。
5. `release-plz.yml` が続けて動く。
   1. release-plz が `vX.Y.Z` タグを打ち、下書きの GitHub Release を作る
      （タグを打つのは `emela-cli` パッケージだけ）。
   2. `build` が Linux と macOS で tarball を、Windows で zip を作り、`playground` が
      ブラウザ版のコンパイラの tarball を作る。どちらも依存のコードを動かすので、
      リポジトリへの書き込み権限を持たせず、作ったものは Actions の artifact で渡す。
   3. `publish-release` が artifact と `SHA256SUMS` を Release に載せ、下書きを公開する。
      配布物に過不足があるときと、載せたものが artifact と違うときは、公開せずに失敗する。
      載せる途中で失敗したら、この job をやり直せばよい。公開済みの Release は、やり直しても書き換えない。
      中身が artifact と同じなら成功し、違えば失敗する。
   4. `pin-nix` が tarball の hash を `nix/versions.json` に書く PR を開き、merge queue に入れる。
      これが main に入ると、flake の `emela` がその版を取ってくる。手で pin し直すときは `nix/pin.sh vX.Y.Z`。

### バージョンの意味（v0.29.0 より後）

v0.29.0 までは `feat:` でも minor を上げていた。それより後は次のとおり。

- minor（`0.30.0`）: stable な機能だけを使うプログラムが壊れうるのは minor だけ。
  コンパイルが通らなくなる、実行結果が変わる、deprecated なものを消す、診断コードを
  振り直す、がこれに当たる。PR タイトルを `feat!:` か `fix!:` にする。
- patch（`0.29.1`）: 追加と修正。stable なプログラムを壊さない。新しい警告や
  deprecation の予告は patch で出してよい。
- experimental な機能（`[intro.experimental]`）は互換性の外にあるので、patch で入れても
  変えても消してもよい。PR タイトルは `feat:` のまま。

### 機能の入れ方

1. 追加だけの小さな機能（std の関数を足すなど）は `feat:` で入れ、patch で出す。
2. 大きな機能や、stable な書き方の意味に触れる機能は experimental な機能として入れる。
   `crates/emela-driver/src/project/experimental.rs` の `FEATURES` と `[intro.experimental]` の表に
   1行足し、規則に "Experimental (`name`)." の印を付ける。patch ごとに作り直してよい。
3. 安定させるとき:
   - 追加だけなら、印を外し `Stage::Stable` にして `feat:` で入れる（patch）。
   - 今の書き方を壊すなら、先に patch で deprecation の警告を出し、次の minor で
     `feat!:` として切り替える。
4. 次のバージョンは `main` で開発する。`feat!:` も用意ができたら `main` に入れてよい。
   `feat!:` が入ると release PR は次の minor になり、それをマージする時期が minor を出す
   時期になる。それまで `main` から patch は出せない。

`main` をビルドした `emela --version` は `0.30.0-dev+<hash>` のように次のバージョンを名乗る。
前のリリースより後のコミットから `crates/emela-cli/build.rs` が決めるので、`Cargo.toml` の
version は release PR がマージされるまで前のリリースのままにする。`[pome].emela` と比べるのは
`Cargo.toml` の version のほう。

## プレリリース（prerelease.yml）

`prerelease.yml` はプレリリースのタグ（`v*-*`，例 `v0.26.0-alpha.1`）の push で動く。
ハイフンのない `vX.Y.Z` では動かないので、release-plz の正式版と二重にならない。
`workflow_dispatch`（入力にタグ名）は、既存のタグで作り直すための予備。

ワークフローがやること:

1. タグ（先頭の `v` を除く）と `emela-cli` の version（workspace の version）が
   一致するか確かめる。違えば失敗する。ビルド後に `emela --version` も確かめる。
2. Linux（`x86_64-unknown-linux-gnu`）、macOS（`aarch64-apple-darwin`）、
   Windows（`x86_64-pc-windows-msvc`）で `cargo build --release --bin emela` を走らせ、
   tarball（Windows は zip）に固める。
3. GitHub Release を prerelease として作り（本文は `--generate-notes`）、
   2つの tarball と zip、`SHA256SUMS` を載せる。同じタグの Release が既にあれば差し替える。

`nix/versions.json` には載せない（正式版だけ）。

### 出し方

1. version を上げる PR を出す。`Cargo.toml` の `[workspace.package]` の `version` と
   `[workspace.dependencies]` の `emela-*` の `version` を `X.Y.Z-alpha.N` にし、
   `cargo build` で `Cargo.lock` も更新する。
2. その PR をマージし、マージしたコミットでタグを打って push する。

   ```sh
   git tag vX.Y.Z-alpha.N
   git push origin vX.Y.Z-alpha.N
   ```

3. `prerelease.yml` が prerelease を作る。Actions の実行と Releases を確認する。

タグと version がずれていたら、ワークフローはビルドの前に失敗する。そのときは
タグを消して（`git push origin :refs/tags/vX.Y.Z-alpha.N`）、version を直してから
打ち直す。

## VSCode 拡張（vscode-release.yml）

`editors/vscode` の拡張は Visual Studio Marketplace の publisher `Emela` から出す
（拡張の ID は `Emela.emela`）。version は、その時点の `emela` バイナリの version にそろえる。

`vscode-release.yml` は `editors/vscode` を触る PR ごとに `.vsix` を作り（Actions の
artifact に載る）、`editors/vscode/vX.Y.Z` タグの push で Marketplace に公開する。タグに
`/` があるので、`prerelease.yml`（`v*-*`）にも release-plz の `vX.Y.Z` にも当たらない。

`out/extension.js` にまとめた npm のパッケージのライセンスは、`esbuild.mjs` がビルドのたびに
`out/THIRD-PARTY-LICENSES.txt` に集め、`.vsix` に入れる。使ってよいライセンスは `esbuild.mjs` の
`accepted` に並べてあり、それ以外のパッケージや、ライセンスのファイルがないパッケージが入ると、
ビルドが落ちる。

### セットアップ（初回のみ）

公開は Trusted Publishing で、Secret は置かない。`vsce publish --oidc` が GitHub の OIDC
トークンを Marketplace の資格情報に替える（`--oidc` は `@vscode/vsce` 4.1.0 から）。

1. https://marketplace.visualstudio.com/manage で publisher `Emela` を選ぶ。
2. **Trusted Publishing** の **Create** で policy を作る。
   - repository owner: `emela-lang`
   - repository name: `emela`
   - workflow: `vscode-release.yml`
   - environment: `vscode-marketplace`

   policy ではタグを指定できないので、公開できる ref は environment の側で絞る。
   `vscode-marketplace` は `editors/vscode/v*` のタグだけを通す（Settings → Environments）。
   policy の environment を空にすると、`vscode-release.yml` を書き換えたブランチからも
   公開できてしまう。
3. まだ一度も公開していない拡張を Trusted Publishing で出せるかはドキュメントに書かれて
   いない。最初の公開が失敗したら、Actions の artifact の `emela.vsix` を
   https://marketplace.visualstudio.com/manage の publisher `Emela` の画面から手で上げる。
   2回目からは workflow で出る。

### 出し方

1. `editors/vscode/package.json` の `version` を上げ（`npm version X.Y.Z --no-git-tag-version`
   なら `package-lock.json` も変わる）、`editors/vscode/CHANGELOG.md` に節を足す PR を出す。
2. その PR をマージし、マージしたコミットでタグを打って push する。`editors/vscode/v*` の
   タグを作れるのは admin だけ（ruleset `protect-publish-tags`）。

   ```sh
   git tag editors/vscode/vX.Y.Z
   git push origin editors/vscode/vX.Y.Z
   ```

3. `vscode-release.yml` がタグと `package.json` の version を比べ、合えば公開する。
   違えば公開の前に失敗するので、タグを消して（`git push origin :refs/tags/editors/vscode/vX.Y.Z`）
   version を直してから打ち直す。

## インストール

```sh
# 最新の正式版（prerelease は選ばれない）
curl -fsSL https://emela.dev/install.sh | sh

# 版を指定する（prerelease も可、先頭の v は省略可）
curl -fsSL https://emela.dev/install.sh | EMELA_VERSION=v0.24.0 sh
```

`EMELA_CHANNEL=nightly` は最新の prerelease を選ぶ。

## 補足

- crates.io へは publish しない（`release-plz.toml` の `publish = false`）。配布物は
  `emela` バイナリの tarball のみ。Cargo.toml には `publish = false` を書かない。
  書くと release-plz がそのパッケージを丸ごと飛ばし、`emela-cli` のタグも打たれない。
- release-plz（`git_only`）は最新の正式版のタグのコミットで `cargo package` を走らせる。
  そのため workspace の内部の依存には `version` を付け、循環になる dev 依存
  （emela-types → emela-core）は path だけにする。
- 全部のクレートが `release-plz.toml` で同じ `version_group` に入っている。release-plz は
  コミットが触ったディレクトリのクレートだけを「変更あり」と見るので、これがないと
  `emela-cli` 以外だけを触ったコミットでは version が上がらず、タグも出ない。
  CHANGELOG は `emela-cli` の `changelog_include` でほかのクレートのコミットを拾う。
- `Cargo.lock` だけを変えるコミット（依存の更新）は、どのクレートのディレクトリにも触れないので、
  タイトルが `fix(deps):` でも `chore(deps):` でも release-plz は見ない。代わりに、`emela-cli` の
  依存（間接の依存も含む）の版が前のリリースから変わっていると `chore: update Cargo.lock dependencies` という
  コミットがあったものとして扱い、`release_commits` がこれを受けて patch の release PR を開く。
  CHANGELOG に載るのもこの文言なので、脆弱性の修正を含むときは release PR で書き足す。
  前のリリースより後に `crates/emela-cli` を触ったコミットがあるとこの扱いにはならず、
  `feat:` `fix:` `perf:` のコミットが入るまで release PR は開かない。
- 前のリリースは、どのクレートも `vX.Y.Z` のタグで探す（workspace の `git_tag_name`）。
  打つのは `emela-cli` だけ（`git_tag_enable`）。
- release PR の version を手で変えるとき（例: 0.21.0 を 0.20.1 にする）は、PR のブランチで
  次の3つをそろえる。マージすると release-plz はその version のタグを打つ。
  1. Cargo.toml の `[workspace.package]` の `version` と、`[workspace.dependencies]` の
     `emela-*` の `version` すべて
  2. Cargo.lock の `emela-*` すべての `version`（`cargo metadata --locked` が通ること）
  3. CHANGELOG.md の見出し `## [0.20.1](…/compare/v0.20.0...v0.20.1)`
  直した後にほかの PR が `main` に入ると、release-plz は手のコミットが入った PR を閉じて、
  release PR を開き直す（version も元に戻る）。直したらすぐマージする。
- `release-plz-pr` は `release-plz-release` の後に動く。version を手で上げて `main` に
  入れたときに、先にタグを打たせるため。
- 新しいクレートを足すときは `release-plz.toml` の `[[package]]` に `version_group = "emela"`
  で加え、`emela-cli` の `changelog_include` にも足す。最初のリリースのタグにそのクレートが
  入るまでは `git_tag_name = "<crate>-v{{ version }}"` を付ける（理由は `release-plz.toml` の
  コメント）。タグが打たれたら外す。
