# TASK-3B：推論で集合を開いたまま残す（壁 5）

先に `BRIEF.md`，`HANDOFF.md`，`NOTES.md` の「言語側の壁を実装する」の節 5（部品が使う effect を根まで書く件）を読むこと．

## 問題

```emel
fn ticking() {
  wrap(|| {
    t <- Tick
    t.tick()
  })
}
```

- `ticking` は `Box[{ Tick }]` と閉じた集合に推論され，`Box[{ Tock, R }]` を取る fn に渡せない（E4301）．`fn ticking[R]() -> Box[{ Tick, R }]` と書けば通る
- 原因（前のセッションの見立て）：無名関数の R を期待された関数型の集合変数に合わせるとき，推論は集合変数を見つかった集合そのものに固定し，「少なくとも Tick を含む」という開いた形（`{ Tick | ρ }`）を残さない．一般化（`crates/emela-types/src/infer.rs` の `generalize_bounded`）は残った集合変数を型引数にするが，その時点で変数はもう閉じている
- Calyx では，`Clock` を使う部品の fn に `Node[{ Clock, R }]` と書き，それを置く部品すべてにも書く必要がある

## やること

1. 見立てが正しいかを確かめ，どこで集合変数が閉じるかを特定する．NOTES.md に書いてコミット
2. 集合変数を下限だけから解くとき，残りを表す新しい集合変数を付けて開いたままにする形を試す．型注釈の無い fn が `∀R. fn() -> Box[{ Tick, R }]` に推論されればよい
   - 既存のテストの snapshot（推論された型の表示）がどれだけ変わるかを数え，変わり方を NOTES.md に書く．変わった表示が正しいか 1 つずつ確かめる
   - 影響が大きすぎる，または健全でない場合は，実装をやめて理由を書く．それも結果
3. 通ったら，`examples/calyx/main.emelx` の `shelf`，`slow`，`inbox`，`notification` の型注釈を外して通るかを確かめる（ファイルの書き換えはセッション A と衝突するので，一時的な写しで試し，結果だけ NOTES.md に書く）

## 確かめ方

- `cargo gc test -p emela-types`，最後に `cargo gc test --workspace --no-fail-fast` を 1 回
- 小さな再現は scratchpad に置く

## 守ること

- `HANDOFF.md` の「決まりごと」に従う
- 触るのは `crates/emela-types/`（とそのテスト），`experiments/emelx/NOTES.md` だけ．`experiments/emelx/examples/` は並列のセッション A が触っている
- 仕様に書くべき規則（推論の結果がどう変わるか）は NOTES.md に書く
- 迷う点は止まって聞かず，推す方を選んで進め，理由を NOTES.md に残す
