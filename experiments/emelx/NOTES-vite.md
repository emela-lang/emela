# Calyx の Vite plugin（TASK-4A）

2026-12-17．Calyx のアプリを Vite で開発できるようにする．`.emelx` を書き換えるとブラウザに反映され（HMR），最初のページは Node.js で描いた HTML を返す（SSR）．

## 結論

- 4 つともできた．plugin（`vite-plugin-calyx/`），HMR の 2 段（根から描き直す，部品の状態を場所で持ち越す），SSR の 2 段（描き直して差し替える，節点を使い回す hydration），`vite build --ssr` と build 時の prerender
- コンパイラは変えていない．Calyx は host の入口だけ（`run` の終わり方，`unmount`，`render`，`Watched` の init と release，`Dom` の操作 5 つ）．`draw`，`redraw`，`refresh` には触れていない．hydration は `dom.mjs` の中だけで行う
- Calyx は写さず，シンボリックリンクで参照する．Pome にするには `examples/calyx/` の組み替えが要り，並列のセッション B と衝突するので見送った

セッション B（TASK-4B）とは 2026-12-19 に統合した．下の「4. TASK-4B との統合」で，2 と 3 に書いた作りの一部を置き換えた．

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

### 第 2 段：状態を持ち越す

- 鍵は部品の「場所」にした．部品の箱（`<calyx-slot>`）とその祖先が，それぞれ親の何番目の子かを根まで並べたもの（`0.2.1` など）．slot の番号は描いた順に振るので，部品を 1 つ足すとそれより後の部品の番号がすべてずれる．場所なら，ずれるのは同じ親の中で後ろにある兄弟だけで済む．名前で控える形（部品に名前を書かせる）は，書き手に仕事を足すので取らなかった
- 型が変わったかは形で見る．Emela の値の JS での表し方は仕様に無い（`[target.js.value]`）．今のコンパイラではレコードが `$tag` と field を持つ object なので，field の名前と並び，各値の JS の型（number，string，boolean，object）を比べ，同じ variant のレコードの中へは入って比べる．型の名前は値に残らないので見ない
- Calyx の変更は `Watched`（状態の handler）だけ．`draw` などには触れていない
  - init：`dom.mjs` の `restore(name, at, init)` が，控えた値のうち同じ場所のものを，形が `init` と同じなら返す．違えば `init`
  - release：`keep(name, value)` が今の値を渡す．host は `unmount` の最中だけ控え，それ以外（`<show>` で隠したときなど）は捨てる．部品が画面から消えたら状態を捨てる，という今の振る舞いは変えない
  - 控えた値は新しいプログラムの最初のイベント（クリックか入力）で捨てる．取り戻されなかった値が，後で出てきた部品に渡らないため
  - 控えた値は `globalThis` に置く．`dom.mjs` 自体が変わると新しいプログラムは `dom.mjs` の新しい instance を使うため
- 確かめたこと（terminal-browser）
  - counter を 3 回押し，入力欄に `Ann` と打ち，`details` を開いてから見出しを書き換えた：目印は残り，`count: 3`，`hello, Ann`，入力欄の値，`details` の中身がそのまま残った
  - `Count(n: Int)` を `Count(n: String)` に変えた：count は初期値に戻り，ほかの部品の状態は残った
  - 台本（`emela run main.emelx`）と `cargo gc test -p emela-driver markup` は通る
  - bench（500 行）：mount の CPU 時間は揺れの内で変わらない．ヒープは 12.8MB → 12.9MB（部品ごとに場所の文字列を 1 つ持つ）
- 限界
  - 同じ親の中で前に部品や要素を足すと，後ろの兄弟の場所がずれる．ずれた先の部品と状態の形が同じなら，別の部品の状態を受け取る（同じ型の counter を 2 つ並べて前に 1 つ足すと，新しい方が古い 1 つ目の値をもらう）．形が違えば初期値になる
  - リストの中身の型や，初期値と別の variant の中身の型が変わっても気づかない（`List[Int]` を `List[String]` にしたが初期値が `[]`，など）．そのときは古い値がそのまま渡り，表示か処理がおかしくなる．Int と Float も区別しない．確かに見分けるには，コンパイラが型の指紋を値か部品に付ける必要がある（コンパイラは変えない決まりなので，提案に留める）
  - 部品の外の状態（`State.run` を部品の外で回すもの）は持ち越さない．Calyx の部品の状態だけ

## 3. SSR

### 第 1 段：Node.js で描いた HTML を返し，ブラウザは描き直して差し替える

- Calyx の host の入口（`draw` などには触れていない）
  - `Calyx.render(app) -> String`：`run` と同じく根に描き，描き終わるのを待って（`Dom.until_settled`），ページを HTML にして返す．返る前に `hosted` の group が部品を中断する
  - 「描き終わった」は host が決める．`dom.mjs` の `untilSettled` は，event loop の 3 回続けての番でページへの仕事（節点の生成，書き込み，出し入れ，mailbox を開く）が無ければ解く．runtime は仕事の途中でも時々 event loop に戻るので（`[target.js.event-loop]`），1 回では足りない．部品が起動時に待つ処理（`<spawn>` の `sleep` など）は待たない．その間の描画は HTML に入らない
  - `Dom.markup()`：`html()`（台本用．Calyx の箱と隠れた要素を省く）と違い，箱（`calyx-slot` など），`hidden`，属性をそのまま出す．ブラウザで描き直したものと同じ形になる
  - `Calyx.run` は描き終わるのを待ってから `Dom.drawn()` を呼ぶ．根（`#app`）に `data-calyx-ssr` が付いたページでは，`dom.mjs` の `root()` がページの外に別の根を作ってそこへ描かせ，`drawn()` でページの根と 1 回の `replaceWith` で差し替える．描きかけのページは見えない
- plugin
  - 開発サーバの middleware が `/` と `/index.html` を受け，`index.html` を Vite に通し，`calyx:app` を `ssrLoadModule` で読んで `render()` を呼び，`<div id="app"></div>` に入れて `data-calyx-ssr` を付ける．アプリが `render` を export しないときは何もしない（option `ssr: false` で止められる）
  - `dom.mjs` の Node.js の DOM は process に 1 つなので，`render` は 1 つずつ走らせる
  - `.emelx` を書き換えると，ブラウザ用と SSR 用の 2 つの環境に通知が来る．ビルドは通知の時刻ごとに 1 回にまとめる
  - `vite build --ssr` で Node.js 用の bundle（`dist-ssr/main.js`）を作る．入口は Emela の出力の `main.mjs`．`--ssr calyx:app` と書くと，Vite が plugin より先に path として読んでしまうので，plugin が `config` で入口を置き換える
  - 例のアプリの `npm run build`：ブラウザ用の `vite build`，`vite build --ssr`，`prerender.mjs`（`render()` の HTML を `dist/index.html` に入れる）．build 時に 1 回描く形（静的な HTML）．要求ごとに描く server は作っていない（`dist-ssr/main.js` の `render` を呼べば書ける）
- 確かめたこと
  - `curl localhost:5291/`：`<div id="app" data-calyx-ssr>` の中に描いた HTML が入る．`.emelx` を書き換えると，次の `curl` は新しい HTML を返し，ブラウザは HMR で追う（読み込み直さない）
  - terminal-browser：ページを開いた後の `#app` は `data-calyx-ssr` が外れた新しい根で，その `innerHTML` は SSR の HTML と同じ（listener の印 `data-click` を除く）．クリックも効く
  - `npm run build` の後 `vite preview`：`dist/index.html` に描いた HTML が入っていて，ブラウザで同じように動き出す
  - 台本の出力は変わらない．`examples/calyx/index.html`（SSR なし）もそのまま動く
- 見た目の切り替わりが無いことは，差し替えが `replaceWith` 1 回であること（その前後とも描き終わった DOM）で担保している．paint の記録までは取っていない

### 第 2 段：hydration

- 描いてある DOM の節点を使い回し，binding と listener をその節点に付ける．Calyx の `draw` には触れず，host（`dom.mjs`）だけで行う．`draw` は `Dom.element` で節点を作ってから `Dom.append` で親に入れるので，host は「入れられた先」を見て節点を決められる
  - hydration の間（根に `data-calyx-ssr` があり，`drawn` が呼ばれるまで），`element` と `textNode` は節点の代わりに `Pending` を返す．`Pending` は自分に対する操作（`set_text`，`set_prop`，`set_hidden`，`listen`，子を入れる）を控える
  - `Pending` が描いてある親に入れられると，その親のまだ取られていない子を前から見て，同じ種類（同じタグ，またはテキスト）の最初の節点を取る．取った節点の属性は消し，控えた操作を当てる（Calyx は要る属性をすべて自分で付ける）．テキストは値が違えば書き直す．同じ種類が無ければ新しく作り，次の子の前に入れる
  - 照合は親ごとに，入れられたときに行う．部品は親を描き終えた後に自分の task で描き始めるので，節点が求められる順はページの順（前順）と違う．ページを 1 回なめる形では合わない
  - `hosted` が始めに根を空にする（`dom.clear(root)`）のは，hydration のときだけ 1 回飛ばす
  - `drawn`（描き終わり）で，誰も取らなかった HTML の節点を外し，根の印を消す．以後は普通の節点を返す．HMR で描き直すときは印が無いので普通に描く
  - 第 1 段の「別の根に描いて差し替える」形は `data-calyx-ssr="replace"` で残した
- 使い回すために，SSR の HTML（`markup`）は Calyx の箱と隠れた要素を省かずに出す（第 1 段で用意した）
- 確かめたこと（terminal-browser）
  - 例のアプリ：HTML の 19 個の節点をすべて使い回した（`globalThis.__calyxHydration` に `{ html: 19, taken: 19 }`）．hydration の後，クリック，入力，`<show>` の開閉が効く．`<show>` で隠した箱は隠れたまま
  - 食い違う HTML（見出しのタグ違い，余分な `<p>` と `<span>`，テキストの無い `<label>`，中身の無い部品の箱）を根に入れて `start()`：使い回したのは 15 個中 9 個（食い違う 6 個以外のすべて）．最後の DOM は普通に描いたものと同じ（listener の印を除いて `innerHTML` が一致）
  - hydration の後の HMR（状態の持ち越しも）が効く
  - 台本の出力と `cargo gc test -p emela-driver markup` は変わらない．bench（500 行）の mount も変わらない（Node.js では `Pending` を使わない）
- 限界
  - 食い違いがあると，描き終わるまでの間，HTML の余分な節点と新しく作った節点が両方見える．`drawn` で余分な方が消える
  - HTML を描いた時とブラウザで描く時で値が違うテキスト（時刻など）は，書き直されて切り替わる
  - 描き終わるまでのクリックは届かない（listener が付く前）．SSR の HTML のボタンは押せても何も起きない
  - `<input>` に打ちかけの文字は，Calyx が `value` を設定し直すので消える（HTML が届いてから JS が動くまでの間に打った分）

## 最後の確かめ

- `cargo gc test --workspace --no-fail-fast`：3083 件すべて通った

## 4. TASK-4B との統合（2026-12-19）

`experiment/emelx-4b`（`69f3647c` まで．`calyx-loop` を含む）を取り込んだ．git の衝突は `dom.mjs` の `listen` だけだったが，B が `<each>` の行を箱なしで `fragment` と `place` から入れる形に変えていたので，hydration をそれに合わせた．

- `fragment`：hydration の間は子を並べて持つだけの `PendingFragment` を返し，`nodes` がその `Pending` の列を返す
- `place`：一覧を最初に描くとき（終わりの印がまだ入れたばかりの位置にあるとき）は，行を親の次の子から順に照合し，終わりの印を行の後ろに移す．それ以外は仮の節点を作ってから B の並べ替えに渡す
- 一覧の終わりの印は空のテキストで，HTML に現れない．空のテキストは照合せず必ず作る（しないと一覧の後ろのテキストを取る）
- `Pending` への操作は closure でなく関数と引数で控える．普通の描画では closure を作らない
- クリックは B の形（document で 1 回だけ聞き，節点の `$click` を見る）．ブラウザの節点に `data-click` は付かない
- 状態の持ち越しの場所は，描くときでなく外すときに計算する．描くときに計算すると，箱なしの一覧では行ごとに兄弟を数えて行数の 2 乗になる．並べ替えや削除の後の場所で控えるので，描き直した一覧とも合う

確かめたこと

- 例のアプリに，行ごとに状態を持つ一覧（`tasks`）を足した．HTML の 48 個の節点をすべて使い回した．行のクリック，並べ替え（同じ節点が動く），足す，消すが効く
- 並べ替え，足す，消すをした後に見出しを書き換えた：一覧の並びと，行の `(done)` が残る
- 崩した HTML（行が 1 つ足りない，1 つ多い，行が無い，空）から `start()`：どれも最後の DOM は普通に描いたものと同じで，クリックと並べ替えが効く．使い回しは順に 42/42，48/54，30/30，0/0
- 台本の出力は 4b と同じ．bench（500 行）は 4b と揺れの内で同じ（mount 40.5ms と 41.3ms，ヒープは 0.1MB 増）．jfb は流し直していない
- `npm run build`（prerender まで）と，workspace のテスト 3083 件が通った
- `calyx-loop` は自分の `dom.mjs` を持ち，plugin，HMR，SSR には対応していない
