# Calyx の Vite plugin（TASK-4A）

2026-12-17．Calyx のアプリを Vite で開発できるようにする．`.emelx` を書き換えるとブラウザに反映され（HMR），最初のページは Node.js で描いた HTML を返す（SSR）．

## 1. Vite の plugin と例のアプリ

動かし方

```sh
cargo build -p emela-cli
cd experiments/emelx/examples/calyx-vite
npm install
EMELA=$PWD/../../../../target/debug/emela npx vite        # 開発サーバ
EMELA=$PWD/../../../../target/debug/emela npx vite build  # dist/ に出す
```

作ったもの

- `vite-plugin-calyx/index.mjs`．option は `entry`（Emela の入口，Vite の root から）と `emela`（無ければ環境変数 `EMELA`，それも無ければ `PATH` の `emela`）
  - 起動時（`buildStart`）と，`.emel` か `.emelx` が変わるたびに `emela build <entry>` を走らせる．ビルドは 1 本ずつ．走っている間の変更は，終わった後にもう 1 回にまとめる
  - 出力の場所は `[module.name]` の規則どおり．入口から上に `Pome.toml` を探し，あればその project の `target/emela/js`，無ければ入口のディレクトリの `target/emela/js`
  - `calyx:app` が出力の `main.mjs`．アプリの `@export(js, ...)` がその export
  - `virtual:calyx/client` がアプリを始め，開発中は新しいビルドに差し替える（2 の HMR）
  - `target/emela/` は Vite に見張らせない（Emela が書く途中の file を拾わないため）．書き終えてから plugin が module を無効にして HMR に渡す
  - ビルドの誤りは Vite の error overlay と端末に出す．`vite build` では誤りで止める
- `examples/calyx-vite/`：`app/main.emelx`（counter，入力欄，`<show>`），`index.html`，`public/style.css`，`vite.config.mjs`，`package.json`（vite 8.4.4）

Calyx を写さずに使う方法

- 選んだ形：`app/calyx.emel` と `app/dom.mjs` を `examples/calyx/` へのシンボリックリンクにし，plugin が `file:` の import を解決する
- Pome の依存は使えなかった．依存する側から見えるのは依存先の `src/` の下の module で（`[module.pome]`），根の名前の module は `src/lib.emel`．`examples/calyx/` は単一ファイルの形（`main.emelx` の隣に `calyx.emel`）なので，Pome にするには `src/lib.emel` へ移す組み替えが要る．並列のセッション B が `examples/calyx/calyx.emel` を書き換えているので，今は動かさない
- 相対の参照（`import ../calyx/...`）は無い．単一ファイルの形で読まれる module は入口と同じディレクトリの `.emel` だけ（`[module.name]`）
- シンボリックリンクで分かったこと：`calyx.emel` はリンク越しに読まれ，module `Calyx` になる．`@external(js, "./dom.mjs", ...)` の file は，driver がリンクを解決してから source root の下かを比べるので（`host_files.rs` の `place`），`examples/calyx/dom.mjs` は root の外と見なされ，出力に写されず `file:///.../examples/calyx/dom.mjs` で import される（`[target.js.external]` の「どの root の下にも無い file」）．Vite はこの `file:` URL を解決しないので，plugin の `resolveId` が path に直す．root の外の file を配信できるよう，リンク先のディレクトリを `server.fs.allow` に足す
- コンパイラは変えていない．リンク先を写さないのは仕様どおりの振る舞い

確かめたこと

- `vite`：terminal-browser で開き，3 つの部品が描かれ，クリックと入力が効く
- `vite build` から `vite preview`：同じように動く．runtime の `node:fs` と `node:url`（Node.js だけで使う動的 import）を Vite が「browser 向けに外した」と警告する．害は無い
- `examples/calyx/index.html` の CSS の誤りを見つけて直した．`calyx-show { display: contents }` が `hidden` の属性に勝ち，`<show>` で隠したはずの子が見えていた．`calyx-show[hidden] { display: none }` を足した（`examples/calyx-vite/public/style.css` も同じ）

## 2. HMR

### 第 1 段：根の部品を外して描き直す

項目 1 の client が「外す」入口を前提にするので，1 と同じコミットに入れた．

- Calyx に「外す」入口を足した（host の入口だけ．`draw`，`redraw`，`refresh` は触らない）
  - `Calyx.run` は `forever()`（終わらない `Deferred`）を待っていた．代わりに `Dom.until_unmounted()` を待つ．`Calyx.unmount()`（`Dom.unmount()`）でそれが返り，`hosted` の `Task.Group` の release が根の部品の task を中断する．部品の `Alive` の release が mailbox を閉じて箱を空にするので，根は空になる（`[task.group]`：release は残った task を中断し，巻き戻るまで待つ）
  - `dom.mjs` の `untilUnmounted` と `unmount`．`unmount` が `run` の待ちより先に来たときは覚えておき，次の待ちをすぐ返す（`start()` は Promise を返してすぐ戻るので，すぐ外されることがある）
- アプリは `start`（`Calyx.run`）と `unmount`（`Calyx.unmount`）を `@export` する．`virtual:calyx/client` は `start()` の Promise を持ち，`import.meta.hot.accept("calyx:app", ...)` で新しい `main.mjs` を受け取ると，古い方の `unmount()` を呼んで Promise が終わるのを待ち，新しい方の `start()` を呼ぶ
- 差し替えの流れ：`.emelx` の変更 → plugin の `hotUpdate` がビルド → `target/emela/js/` の module を無効にし，`main.mjs` を HMR の起点として返す → client の accept が受ける．`dom.mjs` が変わったときも Vite の普通の HMR で `main.mjs` を通って同じ accept に届く
- シンボリックリンクの先の変更は 2 回通知される（リンクの path と，plugin が見張らせた実体の path）．リンクの path の方は捨てる

確かめたこと（terminal-browser．`window` に目印を置き，読み込み直されていないことを見た）

- 見出しを書き換えて保存：目印は残り，見出しが変わり，counter は 0 に戻る（状態は捨てる）
- 型の誤りを入れて保存：overlay に emela の誤りが出て，ページは前のまま動く．直して保存すると描き直る．ただしこのときは Vite の client がページを読み込み直す（誤りの後の最初の更新では読み込み直す作り）
- `examples/calyx/calyx.emel` と `dom.mjs`（リンクの先）を書き換えて保存：1 回だけビルドし，描き直る．その後もクリックと `<show>` が効く
