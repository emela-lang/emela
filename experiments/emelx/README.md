# .emelx の実験（Project Calyx）

Emela のソースに markup（XML 風の木）を書けるようにし，その上で UI を作れるかを確かめた実験．このブランチ `experiment-emelx` は emela のハードフォークで，main には戻さない．言語とコンパイラにも手を入れているので，試すときはこのブランチでコンパイラをビルドする．

```emel
fn counter() {
  Calyx.component(Model(count: 0), || {
    m <- State[Model]
    <row>
      <label>Count: #{m.get().count}</label>
      <button on_click={|| m.update(|x| Model(count: x.count + 1))}>+1</button>
    </row>
  })
}
```

- markup を書けるのは拡張子 `.emelx` のファイルだけ．markup は関数の呼び出しに脱糖される（`<button on_click={f}>+1</button>` は `button(on_click: || f, children: [|| text("+1")])`）．タグは普通の名前解決で fn に落ちるので，どのライブラリの markup かは import で決まる
- Calyx は `.emelx` で書く小さな UI ライブラリ．部品は 1 回だけ走り，状態を読んだ箇所（テキスト，属性，`<show>` の条件，子の木）だけが再実行される．仮想 DOM は持たない．状態は普通の `State` で，signal の型は無い

## ビルド

Rust（Cargo）と Node.js 22 以上が要る．リポジトリの根で:

```sh
cargo build -p emela-cli
# target/debug/emela ができる
```

以下では `EMELA=$PWD/target/debug/emela` としてから，例のディレクトリに移って動かす．

## 試す

### Calyx（`examples/calyx/`）

```sh
cd experiments/emelx/examples/calyx

# Node.js で，クリックの台本を流して各手順の後のページを HTML で出す
$EMELA run main.emelx

# ブラウザで．ビルドしてこのディレクトリを配信し，index.html を開く
$EMELA build main.emelx
python3 -m http.server 8000
# http://127.0.0.1:8000/index.html
```

ブラウザでは，入れ子の counter，`<show>` で出し入れする部品，時間切れかボタンで自分から閉じる通知，todo の一覧（足す，消す，並べ替える，入力）が 1 ページに並ぶ．

描画の負荷を測る:

```sh
$EMELA run main.emelx -- bench
# ヒープも見るとき（GC をかけてから測る）
node --expose-gc target/emela/js/main.mjs bench
```

`woken`（書き込みで起こした部品），`rerun`（走らせ直した binding），`made` `written` `placed` `replaced`（DOM の節点の生成，書き込み，出し入れ，差し替え），`ms`（CPU 時間），`heap` を出す．

| ファイル | 中身 |
|---|---|
| `calyx.emel` | ライブラリ本体（要素の fn，部品，描画，DOM の effect） |
| `dom.mjs` | DOM の側．ブラウザでは本物の DOM，Node.js では HTML を出す小さな DOM |
| `main.emelx` | 例と台本，ブラウザ用の `start` |
| `counter.emelx` | counter の部品と，状態を持たない部品 `badge` |
| `index.html` | ブラウザ用のページ |

### Vite で開発する（`examples/calyx-vite/`）

`.emelx` を書き換えるとブラウザに反映され（HMR．部品の状態は持ち越す），最初のページは Node.js で描いた HTML で届く（SSR と hydration）．plugin は `vite-plugin-calyx/`．詳しくは `NOTES-vite.md`．

```sh
cd experiments/emelx/examples/calyx-vite
npm install
EMELA=$EMELA npx vite          # http://localhost:5173/
EMELA=$EMELA npm run build     # dist/（描いた HTML 入り）と dist-ssr/（Node.js 用）
```

`app/calyx.emel` と `app/dom.mjs` は `examples/calyx/` へのシンボリックリンク．

### 最初の実験の例

```sh
cd experiments/emelx/examples/html_text && $EMELA run main.emelx   # 文字列を組み立てる markup
cd experiments/emelx/examples/counter && $EMELA run main.emelx     # 平らな項目の列で描く最初の counter
```

### 自分で書く

`.emelx` のファイルを作って `$EMELA run` するだけでよい．`emela fmt` で整形でき，LSP も `.emelx` を読む（エディタの設定は `.emel` だけを結び付けているので，`.emelx` を Emela として開くよう設定する）．Calyx を使うなら `examples/calyx/` に置くか，`calyx.emel` と `dom.mjs` を同じディレクトリに写す．

## このブランチで変えた言語とコンパイラ

どれも実験で，仕様（`spec/`）には入っていない．診断の番号（E15xx，E2115，W4410）は仮．詳しくは `NOTES.md` の各節．

- `.emelx`：markup の字句，構文，脱糖，`emela fmt` と LSP の対応
- 引数の既定値：`fn connect(host: String, port: Int = 5432)`．top-level の fn だけ
- 集合を型引数に取る型が自分を参照できる：`enum Node[R] { Element(children: List[fn() -> Node[R] uses { R }]) }`
- 型注釈の無い fn で，effect の集合を開いたまま推論する：`fn ticking() { wrap(|| t.tick()) }` が `Box[{ Tick, R }]` になる
- effect alias を `use` の引数に渡せる：`q <- Queue[Int]` のあと `drain(q)`
- W4410：親が子に渡した closure が，子の中で同じ型の状態を読んでしまう呼び出しの警告
- コンパイラの誤りの修正：`use` の引数を持つ関数型の値を closure が捕まえたときの E4405，`ceval` が集合の型引数を置き換えずに書き戻していた panic

## 文書

| ファイル | 中身 |
|---|---|
| `BRIEF.md` | 実験の目的と，最初に決めたこと |
| `NOTES-vite.md` | Vite の plugin，HMR，SSR（TASK-4A） |
| `NOTES.md` | 試したこと，結果，推す答えと理由．proposal の材料 |
| `HANDOFF.md` | 今の状態と，次にやること |
| `TASK-2.md`，`TASK-3A.md`，`TASK-3B.md` | 途中で各セッションに渡した指示 |

## 分かっている限界

- 再描画は状態 1 つ（`State[Model]` 丸ごと）の単位．一部の field だけを書いても，その状態を読む箇所はすべて走り直す
- 部品 1 つにつき約 12KB のメモリの上乗せがある
- 木を描き直すと DOM の節点を作り直すので，その中の入力欄は focus と打ちかけの文字を失う
- 一覧や枝替えは `<each>` や状態を読む子の thunk で書く．標準の `List.map` や `match` のまま書いて，キーや枝を保つ形にはなっていない
- ブラウザと Node.js（JS ターゲット）だけ．AntiWebUI（native）との接続はしていない
