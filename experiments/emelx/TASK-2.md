# 続きの作業：部品の形（Calyx.component）

前の担当（別の Claude のセッション）が通信エラーで止まったので，その続き．前提と経緯は同じディレクトリの `BRIEF.md` と `NOTES.md` にある．先に両方を読むこと．

このブランチ `experiment/emelx-2` は `experiment/emelx`（コミット `298888ae`）から切った．`NOTES.md` の末尾「部品の形（Calyx.component）」の節は，前の担当が書きかけた未コミットの記録で，そのまま引き継いである．

## 決めたこと

- 状態を持つ部品は `Calyx.component(初期値, || { ... markup })` で書く．1 つ目の引数は状態の初期値，2 つ目は markup を返す関数．返り値は親の markup に置ける部品（`<counter />` と書ける）
- 部品 1 つにつき状態は 1 つ．部品ごとに `type Model(...)` を自分で定義し，中では `m <- State[Model]` で読む．`State[Int]` のような裸の型は使わない
- 状態を持たない部品は，markup を返すただの fn．包みは無し
- 書き手は `State.run`，`Watched`，`mount` を直接書かない．それらは `component` の中に隠す

## 前の担当が分かったところまで

- 「`State.run` の中で body を 1 回呼び，できた Node を値として返す」素直な `component` は通らない．返した Node の中の closure が `State[Model]` を使い，`State.run` が終わった後まで生きるため（`[effect.escape]`）．呼び出し側で E4301 になる
- なので `component` は，値を返す前に `State.run` を抜けてはいけない．部品は「画面にある間，返らない fn」でなければならない（`protos/proc_proto.emel` の形）
- 次に試そうとしていたのは，部品ごとに task を立て，その task の中で `State.run` を回し続ける形

見込みのある形は次のとおり．`component` が返すのは Node そのものではなく「mount されたら動かす closure を持つ Node」にする．closure の中で `State.run` を開き，body を呼び，画面に出して，外されるまで待つ．closure は `State[M]` を外に見せない（中で開いて中で使い切る）ので，`component` の返り値の型から `State[M]` が消える．

```emel
# 骨組み．このとおりに通るとは限らない
pub fn component[M, R](init: M, body: fn() -> Node[{ State[M], R }]) -> Node[R] {
  Component(run: |host| {
    State.run(init, || {
      with Watched[M](name: "model") {
        mount(host, body)      # 画面に出して，外されるまで返らない
      }
    })
    ()
  })
}
```

## やってほしいこと

1. 上の方針で `component` を例のライブラリ（今の `Ui`．モジュール名は `Calyx` にしてよい）に足す
2. counter を `type Model(count: Int)` と `Calyx.component(Model(count: 0), || ...)` で書き直す
3. 入れ子を確かめる．自分の Model を持つ親の部品の markup に `<counter />` を 2 つ置く．2 つが別々の状態を持つこと，親の状態と子の状態が混ざらないこと，親が子に引数を渡せることを実行して見せる
4. 状態を持たない部品（引数を受けて markup を返す fn）を，状態を持つ部品の中から使う
5. 部品が画面から消えたとき（親の条件分岐で子が外れたとき）に，子の状態が捨てられ，子が待っていた処理が中断されることを確かめる．無理なら，何が足りないかを書く
6. 部品が自分から閉じる形も試す．`Deferred` に理由を入れて待つ形（下の「参考」）を，`component` と組み合わせられるか

通らない箇所があれば，回避する前にまず原因を `NOTES.md` に書く（型の制限なのか，`[effect.escape]` なのか，`[task.group]` の規則なのか）．そのうえで回避策があれば試す．引数の既定値と `Node[R]` の自己参照は，言語側の問題として扱い，直さなくてよい．

## 参考：部品が自分から閉じる形

次の形は emela 0.29.0 で動くことを確かめてある．閉じる経路が 2 つ（時間切れとボタン）あっても，surface の破棄は with の出口の 1 か所だけになる．

```emel
fn notification(name: String, ms: Int, click_at: Int) {
  with closed = Deferred[Reason], s = FakeSurface(name:, click_at:), tasks = Task.Group {
    clock <- Clock
    s.draw("shown")
    tasks.start(|| {
      clock.sleep(ms)
      _ = closed.complete(Expired)
      ()
    })
    close_button = Button(label: "x", on_click: || {
      _ = closed.complete(Dismissed)
      ()
    })
    tasks.start(|| run_ui(s, [close_button]))
    reason = closed.await()
    s.draw("closing (#{reason})")
  }
}
```

## 進め方（通信が切れても失わないために）

- 上の 1 から 6 を 1 つ終えるごとに，`NOTES.md` に結果を書いてローカルにコミットする．まとめて最後にコミットしない
- 最初に，引き継いだ `NOTES.md` の差分をそのままコミットする
- 長いコマンド出力を何度も読み込まない．テストは関係する crate だけ回し，全体は最後に 1 回

## 守ること（BRIEF.md と同じ）

- push しない．PR も issue も作らない
- `spec/` と `tools/spec` は書き換えない
- Cargo は `cargo gc` 経由
- `.emel` の挙動は変えない．既存のテストを壊さない
- コードのコメントは英語．`NOTES.md` と報告は日本語（結論から，箇条書きで，句読点は ．，）．勝手な呼び名を作らない（`{}` の中の式は「`{}` の中の式」，引数なしの closure は「closure」と書く）
- 迷う点は止まって聞かず，推す方を選んで進め，理由を `NOTES.md` に残す
