# .emelx の実験（Project Calyx）

このブランチ `experiment/emelx` は emela のローカルなハードフォーク．main には戻さない前提で，`.emelx`（markup を書ける Emela のソース）がコンパイラの上で成り立つかを確かめる．

## 何のための実験か

- Project Calyx は，Emela で UI を書けるようにする取り組み．掲げているのは次の 3 つ
  - Emela の build にそのまま乗る（別の前処理や bundler の plugin を要らなくする）
  - XML 風の構文で木を書ける
  - 状態と非同期を effect system で書く（`State` と handler と task．signal の型も `useEffect` も持ち込まない）
- 最終的な host は AntiWebUI（https://github.com/bea4dev/AntiWebUI ．Rust と wgpu の native UI．部品の関数は 1 回だけ実行され，変わる箇所だけを closure で再実行する）．browser は後回し
- この実験の範囲は構文と脱糖まで．AntiWebUI との接続，native の callback（E5201），イベントループはやらない

## ここまでに決めたこと

- markup を書けるのは拡張子 `.emelx` のファイルだけ．`.emel` には書けない
- `.emelx` もモジュールになる．`button.emel` と `button.emelx` は同じモジュール名なので重複（E2003）
- `.emel` から `.emelx` のモジュールを普通に import できる．外から見た型は普通の fn
- markup は関数呼び出しに脱糖するだけ．タグは普通の名前解決で fn に落ちる（`<button on_click={f}>+</button>` は `button(on_click: ..., children: [...])`）．fn は小文字なので，組み込み要素と自作の部品を構文で区別しない
- どのライブラリの markup かは import で決まる．コンパイラは特定のライブラリの名前を知らない
- `{式}` の穴は thunk（`|| 式`）に脱糖する．host が「部品は 1 回だけ実行し，穴だけ再実行する」作りだから
- 言語の意味論は変えない．`[effect.escape]` も handler の規則もそのまま

## 決まっていないこと（実験で答えを出してほしい）

1. 穴の脱糖の範囲．文字列リテラルの属性（`class="a"`）と裸のテキストの子は値のままにし，`{}` だけ thunk にするか．全部 thunk にするか．要素の fn の型がどうなるかを両方書いて比べる
2. `on_click={increment}` のように関数値を渡す穴．thunk にすると「関数を返す関数」になる．どう扱うのが素直か
3. タグの中のテキストの字句規則．裸で書かせる（`<p>hello</p>`）か，文字列リテラルだけにする（`<p>{"hello"}</p>`）か．既存の字句（`[lex]`）と衝突する箇所を洗い出す
4. `<` の曖昧さ．Emela の型引数は `[]` なので式の先頭の `<` は空いているはずだが，比較演算子，行の継続規則（`[lex.continuation]`）との衝突が無いか
5. 属性名．`aria-pressed` のような `-` 入りを認めるか．AntiWebUI が先なので HTML に引きずられる必要はない
6. 子が 0 個，自己終了タグ（`<input />`），fragment（複数の根）の扱い
7. `main.emelx` と `lib.emelx` をエントリにできるか．test root の `.emelx` を読むか
8. `emela fmt` と LSP が `.emelx` をどこまで扱えれば実験として足りるか．まずは parse して落ちないことまででよい

## 作ってほしいもの

- `.emelx` を読んで parse し，上の脱糖で既存の型検査と codegen（JS target）に流す最小の実装
- 動く例．最低でも次の 2 つを `emela run` で動かす
  - 脱糖先の要素 fn を自前で持つ小さなライブラリ（文字列を組み立てるだけでよい）と，それを使う `.emelx`
  - カウンタ．`protos/proc_proto.emel` と `protos/react_proto.emel` の形（部品は mount の間返らない fn，状態は `State`，観測は `State` の handler）に markup を載せたもの
- 記録．`experiments/emelx/NOTES.md` に，上の 8 点それぞれについて「試したこと，結果，推す答えと理由」を書く．うまくいかなかったことも書く．これが将来 emela-lang/spec へ出す proposal の材料になる

## 手元にある材料

- `protos/proc_proto.emel`：部品を「mount の間返らない fn」として書く形．局所の状態，view の中の handler が捕まえた capability，unmount での release が今の言語で通ることを確かめたもの（emela 0.29.0 で実行済み）
- `protos/react_proto.emel`：`State` の handler を 1 つ挟んで読み書きを観測する形．signal の型が要らないことを確かめたもの
- `protos/action_proto.emel`：event から起動する非同期処理（Queue モード）を fn の形で書いたもの
- `browser-app-draft.md`：browser 向けの古い下書き．model を 1 つの `State[M]` に置く形は今の方向と合わないが，prototype の節と Alternatives は参考になる
- 仕様は `spec/`．`scripts/spec show <name>` で引ける（`lex.source`，`module.name`，`grammar.expr`，`lex.continuation`，`effect.escape`，`effect.handler`，`task.group`）

## 守ること

- push しない．PR も issue も作らない．コミットはこのブランチにローカルで積んでよい（2026-12-17 に本人の判断で `emela-lang/emela` のブランチ `experiment-emelx` へ push した．PR は作らない）
- `spec/` と `tools/spec` は書き換えない（写しなので）．仕様に書くべきことは `NOTES.md` に書く
- Cargo は `cargo gc` 経由で動かす（`cargo gc build`，`cargo gc test`）
- 既存のテストを壊さない．`.emel` の挙動は変えない
- コードのコメントは英語．`NOTES.md` と報告は日本語（結論から，箇条書きで，句読点は ．，）
- コンパイラと LSP は最初のエラーで止まらず，複数のエラーを集める作りを保つ
- 判断に迷う点は止まって聞かず，推す方を選んで進め，理由を `NOTES.md` に残す
