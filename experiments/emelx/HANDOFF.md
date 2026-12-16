# 引き継ぎ（2026-12-16 時点）

ブランチ `experiment/emelx-2`（ローカルのハードフォーク．push しない）．前提は `BRIEF.md`，経緯と結果は `NOTES.md`．この文書は「今どこにいて，次に何をするか」だけを書く．

## 今の状態

- `.emelx`（markup を書ける Emela）は parse，脱糖，型検査，JS の codegen，`emela fmt`，LSP まで通る
- Calyx（`examples/calyx/`）は JS ターゲットの DOM に描く UI になった．部品は 1 回だけ走り，状態を読んだテキスト，`class`，`<show>` の条件だけが再実行される．ブラウザ（`index.html`）と Node.js の台本（`emela run main.emelx`）の両方で動く
- 言語側で実装したもの（`NOTES.md` の「言語側の壁を実装する」）
  - 集合を型引数に取る型の自己参照（`Node[R]` の木）
  - 引数の既定値（`p: T = e`，E2115 は仮の番号）
  - W4410（親と子の状態の型が同じだと混ざる呼び出しの警告，番号は仮）
  - effect alias を `use` の引数に渡す
- コンパイラの誤りを 2 つ直した（quantified な関数型の capture，`ceval` の集合の型引数）．main に戻すなら単独の fix にできる
- テスト：workspace 全体で 3081 件，すべて通る

## 次にやること

優先順．括弧は並列のセッションに渡したもの（下の「並列のセッション」）．

1. Calyx：キー付きの一覧と，子の木の差し替え（セッション A）
   - 今は要素の子が描いたときに決まる．並びが変わる一覧も `{if c { <a/> } else { <b/> }}` も描けない
2. Calyx：入力イベント（セッション A）
   - クリックしかない．`<input>` の値をイベントとして Emela に渡す
3. Calyx：イベントの届け方（セッション A）
   - 今は全イベントが全部品を通る．host が slot から部品への道を持ち，宛先の部品へ直接届ける
   - イベントのコード `slot * 1000 + index` を，衝突しない形にする
4. 推論で集合を開いたまま残す（壁 5，セッション B）
   - 型注釈の無い部品の fn が `Node[{ Clock }]` と閉じて推論され，`Node[{ Clock, R }]` と根まで書く必要がある
5. まだ確かめていないこと
   - LSP の hover とシグネチャ，`emela doc` に引数の既定値が出るか
   - コメントを含む要素の中の `"""` 文字列を，インデントのずれたファイルで整形したとき検証で止まるか
6. proposal の材料をまとめる（emela-lang/spec に出すとき）
   - `NOTES.md` の各節の「仕様に書くこと」を拾う．既定値，`Node[R]` の自己参照，W4410，effect alias を引数に渡す，`.emelx` の構文と脱糖
   - 診断の番号（E15xx，E2115，W4410）は仮．付録 A の空きと合わせて決め直す

## 並列のセッション

2026-12-16 に herdr で 2 つ立てた．どちらも `experiment/emelx-2` から切った worktree で，ローカルにコミットするだけ（push しない）．終わったらこのブランチに取り込むかを本人が決める．

| | 指示 | 触る場所 |
|---|---|---|
| A | `TASK-3A.md` | `experiments/emelx/examples/calyx/`，`crates/emela-driver/tests/runtime/markup.rs` |
| B | `TASK-3B.md` | `crates/emela-types/` |

## 決まりごと（BRIEF.md と同じ）

- push しない．PR も issue も作らない
- `spec/` と `tools/spec` は書き換えない．仕様に書くべきことは `NOTES.md` に書く
- Cargo は `cargo gc` 経由
- `.emel` の既存の挙動を変えるときは，理由を `NOTES.md` に書く．既存のテストを壊さない
- コードのコメントは英語．`NOTES.md` と報告は日本語（結論から，箇条書きで，句読点は ．，）
- 1 項目終えるごとに `NOTES.md` に書いてローカルにコミットする
