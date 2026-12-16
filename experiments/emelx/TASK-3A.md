# TASK-3A：Calyx を AntiWebUI の手前まで進める

先に `BRIEF.md`，`HANDOFF.md`，`NOTES.md` の末尾の節「Calyx を書き直し，JS の DOM に描く」を読むこと．Calyx は `examples/calyx/`（`calyx.emel`，`dom.mjs`，`counter.emelx`，`main.emelx`，`index.html`）．

## やること（この順に．1 つ終えるごとに NOTES.md に書いてコミット）

1. キー付きの一覧と，子の木の差し替え
   - 一覧：`<each items={...} key={...}>` のような要素．並びが変わったら，キーで DOM と部品を対応させ，増えた分を描き，減った分の部品を中断する（`<show>` で外したときと同じく状態を捨てる）
   - 差し替え：`{if c { <a/> } else { <b/> }}` のように要素を返す子の thunk も，読んだ状態が書かれたら木を描き直す．中の部品は中断して始め直す
   - todo の一覧の例（足す，消す，並べ替える）を `main.emelx` に足し，Node.js の台本とブラウザの両方で確かめる
2. 入力イベント
   - `<input>` の値の変化を Emela に渡す（`on_input={|value| ...}` など）．`dom.mjs` はイベントのコードだけでなく値も渡す形にする
   - 例：入力した文字を todo に足す
3. イベントの届け方
   - 今は根から全部品に放送している（`relay`，`pump_shown`）．host が slot から部品の Queue への道を持ち，宛先へ直接届ける形を試す．`Wrote` の放送は残してよい（どの部品が読んだかは部品しか知らない）
   - イベントのコード `slot * 1000 + index` を衝突しない形にする

## 確かめ方

- Node.js：`emela run experiments/emelx/examples/calyx/main.emelx`．テストは `cargo gc test -p emela-driver markup`
- ブラウザ：`examples/calyx` で `emela build main.emelx`，ディレクトリを配信して `index.html`．terminal-browser skill で開いて，ボタンを押して `innerText` を読む（前のセッションの手順は NOTES.md にある）
- 最後に `cargo gc test --workspace --no-fail-fast` を 1 回

## 守ること

- `HANDOFF.md` の「決まりごと」に従う
- 触るのは `experiments/emelx/` と `crates/emela-driver/tests/runtime/markup.rs` だけ．言語やコンパイラに足りないものが見つかったら，直さずに原因を NOTES.md に書く（並列のセッション B がコンパイラを触っている）
- 迷う点は止まって聞かず，推す方を選んで進め，理由を NOTES.md に残す
