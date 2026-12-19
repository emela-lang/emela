# 引き継ぎ（2026-12-17 時点）

ブランチ `experiment/emelx-2`（ハードフォーク．2026-12-17 に `emela-lang/emela` の `experiment-emelx` として push した．main には戻さない）．試す人向けの入口は `README.md`．前提は `BRIEF.md`，経緯と結果は `NOTES.md`．この文書は「今どこにいて，次に何をするか」だけを書く．

## 今の状態

- `.emelx`（markup を書ける Emela）は parse，脱糖，型検査，JS の codegen，`emela fmt`，LSP，`emela doc` まで通る
- Calyx（`examples/calyx/`）は JS ターゲットの DOM に描く UI．ブラウザ（`index.html`）と Node.js の台本（`emela run main.emelx`）の両方で動く
  - 部品は 1 回だけ走る．状態を読んだテキスト，属性（`class`，`value`，`placeholder`），`<show>` の条件，状態を読んだ子の木が再実行される
  - キー付きの一覧 `<each items key render />`，入力 `<input value on_input />`，`<show>`，`<spawn>`，`Calyx.closable`
  - イベントは host（`dom.mjs`）の slot ごとの mailbox から宛先の部品へ直接届く．`Wrote` だけは全部の部品に配る
  - 部品の fn に型注釈が要らない（`fn shelf() { Calyx.component(...) }`）
- 言語とコンパイラで実装したもの（`NOTES.md` の「言語側の壁を実装する」「推論で集合を開いたまま残す」「取り込みと残りの確認」）
  - 集合を型引数に取る型の自己参照（`Node[R]` の木）
  - 引数の既定値（`p: T = e`）．シグネチャのヘルプと `emela doc` にも出る
  - W4410（親と子の状態の型が同じだと混ざる呼び出しの警告）
  - effect alias を `use` の引数に渡す
  - 型注釈の無い fn で，下限だけの集合変数を開いたまま一般化する（`fn ticking() -> Box[{ Tick, R }]`）
  - 診断の番号 E15xx，E2115，W4410 は仮
- 直したコンパイラの誤り（main に戻すなら単独の fix にできる）：quantified な関数型の capture（E4405 の誤検知），`ceval` の集合の型引数（panic）
- テスト：workspace 全体が通る（取り込み前の最後の全体実行で 3083 件．取り込み後は `markup` と `calyx` のテストを流した）

## 次にやること（優先順）

1. 取り込み後の workspace 全体のテストを 1 回流す（`cargo gc test --workspace --no-fail-fast`）
2. Calyx：`<switch on={...}>`．状態を読んだ子の木は，同じ枝のままでも書かれるたびに描き直し，中の部品を始め直す．枝を見分ける値を取り，値が同じ間は木を保つ（`NOTES.md` の TASK-3A の項 1）
3. Calyx：描き直しで DOM の節点を使い回す（同じ形なら差分だけ当てる）．今は描き直すと入力欄ごと作り直され，focus と打ちかけの文字が消える．AntiWebUI でも要る
4. Calyx：描き直しの単位を細かくする．今は「読んだ状態の名前」の単位なので，todo を 1 つ書くと一覧を読むすべての子が走る
5. 文字列リテラルの属性（`placeholder="..."`）も thunk になる件．要素の fn で `String` を受けられない．脱糖の規則を 1 つに保つか，リテラルだけ値で渡すかを，問い 1 の比較に足して決め直す
6. `<each>` のキーを String 以外にする．型引数 K を `==` で比べる制約の書き方が要る（言語側）
7. AntiWebUI との接続（`Dom` effect の handler を AntiWebUI 向けに書く．native の callback E5201 が絡む）
8. proposal の材料をまとめる（emela-lang/spec に出すとき）．`NOTES.md` の各節の「仕様に書くこと」を拾う．既定値，`Node[R]` の自己参照，W4410，effect alias を引数に渡す，推論で集合を開く，`.emelx` の構文と脱糖．診断の番号を付録 A の空きと合わせて決め直す
9. まだ確かめていないこと：コメントを含む要素の中の `"""` 文字列を，インデントのずれたファイルで整形したとき検証で止まるか

## 論点として残すもの（本人から，2026-12-17）

- `<each>` や `<switch>` のような Calyx 専用の要素を足すたびに，「Emela の標準の `List.map` や `match` のまま書けないのはなぜか」という違和感がある．今は，状態を読んだ子の thunk が一覧や枝を返しても，それを 1 つの単位として描き直すしかないので，キーで照合する要素を別に用意している．markup の `{}` の中に `List.map` や `match` を書いたまま，host がキーや枝を見分けられる形（例えば `List.map` の結果に `key` を持たせる，`match` の腕ごとに描いたものを保つ）を考える．一旦は置いて，描画の効率化を先にする

## 並列のセッション（2026-12-16〜17）

どちらも終わり，このブランチに取り込んだ．worktree と workspace は残してある（片付けるかは本人が決める）．

| | 指示 | ブランチ | workspace | 取り込み |
|---|---|---|---|---|
| A | `TASK-3A.md` | `experiment/emelx-3a` | `experiment-emelx-3a`（`wE6`） | merge（`2645f841`，NOTES.md の衝突を手で直した） |
| B | `TASK-3B.md` | `experiment/emelx-3b` | `experiment-emelx-3b`（`wE7`） | fast-forward |

- B の作業中にディスクが一杯になり，本人の了承のもとで 6 つの worktree の `target/` が消され，Finder のゴミ箱も空にされた

TASK-4A と TASK-4B（2026-12-17〜19）も取り込んだ（4a の上で統合してから `experiment/emelx-2` を進めた）．

| | 指示 | ブランチ | 記録 |
|---|---|---|---|
| A | `TASK-4A.md`（Vite の plugin，HMR，SSR） | `experiment/emelx-4a` | `NOTES-vite.md` |
| B | `TASK-4B.md`（jfb，描画の速さ，`calyx-loop`） | `experiment/emelx-4b` | `NOTES-bench.md` |

## 決まりごと（BRIEF.md と同じ）

- push は本人が頼んだときだけ（`origin` の `experiment-emelx` へ）．PR も issue も作らない
- `spec/` と `tools/spec` は書き換えない．仕様に書くべきことは `NOTES.md` に書く
- Cargo は `cargo gc` 経由
- `.emel` の既存の挙動を変えるときは，理由を `NOTES.md` に書く．既存のテストを壊さない
- コードのコメントは英語．`NOTES.md` と報告は日本語（結論から，箇条書きで，句読点は ．，）
- 1 項目終えるごとに `NOTES.md` に書いてローカルにコミットする
