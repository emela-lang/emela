# TASK-4A：Calyx の Vite plugin（HMR と SSR）

先に `README.md`，`HANDOFF.md`，`NOTES.md` の末尾の 2 節（「Calyx を書き直し，JS の DOM に描く」以降と「描画の効率化」）を読むこと．Calyx は `examples/calyx/`．

## 目的

Calyx のアプリを Vite で開発できるようにする．`.emelx` を書き換えると，ブラウザに反映される（HMR）．最初のページは Node.js で描いた HTML を返す（SSR）．

## やること（この順に．1 つ終えるごとに `NOTES-vite.md` に書いてコミット）

1. Vite の plugin（`experiments/emelx/vite-plugin-calyx/`）と，それを使う例のアプリ（`experiments/emelx/examples/calyx-vite/`）
   - Emela はプログラム全体を 1 つの `main.mjs` に出す（`[target.js.module]`）．plugin は `.emel` と `.emelx` の変更を見て `emela build` し直し，その出力を Vite に渡す．`emela` の場所は環境変数か設定で渡す
   - 例のアプリから Calyx（`calyx.emel`，`dom.mjs`）をどう使うか．写しを作らずに済む形（Pome の依存，相対の参照など）を先に調べ，無理なら写す理由を書く
   - ビルド（`vite build`）でも動くこと
2. HMR
   - 第 1 段：書き換えたら，根の部品を外して（状態は捨てる）新しい `main.mjs` で描き直す．ページは読み込み直さない．Calyx に「外す」入口が要る（今の `run` は返らない）
   - 第 2 段（できれば）：状態を持ち越す．部品ごとの状態（`State[Model]` の値）を slot か部品の名前で控え，描き直した部品に渡す．型が変わったときは捨てる．無理なら理由を書く
3. SSR
   - 開発サーバの middleware で，Node.js で Calyx を走らせてページを HTML にする（今の `dom.mjs` の偽の DOM と `html()` がその土台になる）．ブラウザ側はその HTML の上から Calyx を始める
   - 第 1 段：ブラウザ側は描いてある HTML を捨てて描き直す（見た目の切り替わりが無いこと）
   - 第 2 段（できれば）：hydration．描いてある DOM の節点を使い回して binding と listener を付ける
   - `vite build` で SSR 用の出力も作れるか

## 確かめ方

- 例のアプリを `vite` で起動し，terminal-browser skill で開く．`.emelx` を書き換えて反映されるか，SSR の HTML が返るか（`curl`）を確かめる
- Calyx を変えたら `cargo gc test -p emela-driver markup` が通ること．最後に `cargo gc test --workspace --no-fail-fast` を 1 回

## 守ること

- `HANDOFF.md` の「決まりごと」に従う．push と PR はしない
- 記録は `NOTES-vite.md` に書く（`NOTES.md` は並列のセッション B と衝突するので触らない）
- 並列のセッション B（TASK-4B，ベンチマーク）が `examples/calyx/calyx.emel` の描画の内側を速くするかもしれない．こちらが `calyx.emel` を変えるのは，host の入口（外す，HTML にする，hydration）に限り，描画の内側（`draw`，`redraw`，`refresh`）は触らない
- コンパイラを変えたくなったら，変えずに理由を `NOTES-vite.md` に書く
- 迷う点は止まって聞かず，推す方を選んで進め，理由を残す
