# .emelx 実験の記録（Project Calyx）

2026-12-15．ブランチ `experiment/emelx`（emela 0.29.1 からのローカルなハードフォーク）．

## 結論

- `.emelx` はコンパイラの上で成り立つ．lexer のモード 4 つ，parser の規則 1 つ，HIR への脱糖 1 か所，module の収集と entry の検出を足すだけで，型検査と JS の codegen は一切変えずに動いた
- 脱糖は「全部 thunk」を推す．属性の値もテキストも子も `|| 式` にする．値と thunk を混ぜると，同じ引数の型が書き方で変わってしまう（Q1）
- 動く例は 2 つ．`examples/html_text`（文字列を組み立てるライブラリ）と `examples/counter`（`State` の handler で読み書きを観測し，変わったテキストだけを描き直す）
- 実用の前に言語側で要るものが 2 つ見つかった
  - 引数の既定値．無いので，要素の fn は書かれる属性をすべて必須の引数として持つしかない
  - effect 集合を型引数に取る型の再帰（`Node[R]` が `fn() -> Node[R] uses { R }` を持つ形）．今は "not supported yet" で，木を表す型が書けない

## 作ったもの

| 場所 | 内容 |
|---|---|
| `crates/emela-syntax/src/lexer/markup.rs` | markup の字句．モード `MarkupTag`，`MarkupContent`，`MarkupClose`，`MarkupHole` |
| `crates/emela-syntax/src/parser/grammar/markup.rs` | `element`，`attr`，`hole`，`text_run` |
| `crates/emela-syntax/src/validation.rs` の `markup` | 閉じタグの名前（E1502），タグと属性の名前（E1503） |
| `crates/emela-syntax/src/lib.rs` | `parse_markup`，`parse_path`，`MARKUP_EXTENSION` |
| `crates/emela-resolve/src/resolve/lower/markup.rs` | HIR への脱糖（`Call`，`Lambda`，`List`） |
| `crates/emela-resolve/src/source.rs` | `.emelx` もモジュールとして集める．`is_source_file` |
| `crates/emela-driver/src/project/mod.rs` | `main.emelx`，`lib.emelx` を entry にする |
| `crates/emela-driver/src/frontend.rs` | 拡張子で `parse` と `parse_markup` を選ぶ |
| `crates/emela-driver/src/command/fmt.rs` | `.emelx` を整形せず，構文エラーか「未対応」を返す |
| テスト | `emela-syntax/tests/markup.rs`（snapshot，無損失の proptest），`emela-driver/tests/runtime/markup.rs`（2 つの例を `run`，診断の集まり方） |

診断コードは仮に E15xx を使った（spec の付録 A では空いている帯）．E1501 markup のテキストに書けない文字，E1502 閉じていない／名前の違う閉じタグ，E1503 タグや属性の名前が lower name でない．

脱糖を HIR の段に置いた理由．

- 構文木には markup のノードがそのまま残る．型エラーは markup の範囲を指す（`<a href={1}>` の `1` に E3001，`<br></br>` に「`br` に `children` という引数は無い」E3103）
- テキストを前処理で `.emel` に書き換える案は，診断の位置の対応表が要るうえ，LSP が別の木を見ることになるので採らなかった
- 型検査，core，codegen は markup を知らない．HIR に現れるのは普通の呼び出しと無名関数だけ

## 脱糖の規則（実装したもの）

```text
<tag a="s" b={e} c>…</tag>   tag(a: || "s", b: || e, c: || c, children: [...])
<tag … />                    tag(a: …)                      children を渡さない
<tag …></tag>                tag(a: …, children: [])
<>…</>                       fragment(children: [...])
子の要素 <x/>                || x()
子の穴 {e}                   || e
子のテキスト Count: #{n}     || text("Count: #{n}")
```

- `tag`，`text`，`fragment` は普通の名前解決で fn に落ちる．どれも import で決まる
- テキストの空白は，改行を含む空白を両端では消し，途中では空白 1 つにする．改行を含まない空白はそのまま残す

## 8 つの問い

### 1. 穴の脱糖の範囲

試したこと

- 2 案で要素の fn の型を書いた
  - 混ぜる案（文字列リテラルと裸のテキストは値，`{}` だけ thunk）
    - `class="a"` は `String`，`class={c}` は `fn() -> String` になる
    - `div(class: ???)` の `???` に両方を受ける型が無い．Emela には多重定義も一般の合併型も無い（`[data.enum]`）
    - 結果として，ライブラリがどちらか一方を選ぶと，書き手は `"a"` と `{"a"}` のうち片方しか書けない．書き方で型が変わるのは混乱の元
  - 全部 thunk の案

    ```emel
    pub fn div[R](
      class: fn() -> String fails {} uses { R },
      children: List[fn() -> Node fails {} uses { R }],
    ) -> Node uses { R }
    ```

- 全部 thunk の案で 2 つの例を書いて動かした

結果

- 全部 thunk なら属性の型は書き方によらず 1 つに決まる
- 引数の関数型には `fails {}` を書く必要がある．省くと「何で失敗してもよい」になり（`[error]` の省略規則），データ（`Item[R]` など）に入れるときに E3201 が出る．例の ui.emel で実際に踏んだ
- コストは定数の属性にも closure を 1 つ作ること．型の字面が長いこと

推す答え：全部 thunk．

- 型が書き方で変わらない
- host は「穴だけ再実行する」作りなので，どの値も後から評価し直せる形で渡す方が host の自由が大きい

### 2. 関数値を渡す穴（`on_click={increment}`）

試したこと

- `on_click={increment}`，`on_click={|| n.update(|x| x + 2)}`，`on_click={if n.get() < 3 { increment } else { reset }}` を counter の例で書いた
- 要素の fn の型は `on_click: fn() -> (fn() -> () fails {} uses { R }) fails {} uses { R }`，host はクリックのたびに `on_click()()` と呼ぶ

結果

- 3 つとも動いた．3 つ目は数が 3 になると handler が `reset` に変わる．「関数を返す関数」は無駄ではなく，状態に応じて handler を替える意味を持つ
- 型の字面はさらに長くなる

検討して捨てた案

- 中括弧なしの `on_click=increment` を「値として渡す」形にする．Q1 と同じく引数の型が書き方で変わるので捨てた
- `on_` で始まる属性だけ thunk にしない．ライブラリの命名規約をコンパイラが知ることになり，BRIEF の「コンパイラは特定のライブラリの名前を知らない」に反するので捨てた

推す答え：特別扱いしない．関数値の穴も他と同じく `|| 式` にし，host が評価してから呼ぶ．型の長さは，型の別名か標準の `Attr[A, R]` 風の型で後から短くできる．

### 3. タグの中のテキストの字句

試したこと

- 裸のテキストを書けるようにした．`<p>it's 100% # not a comment</p>`，複数行のテキストを例で書いた
- テキストの中の `#{}` を文字列と同じ補間にした（`<label>Count: #{n.get()}</label>`）

既存の字句（`[lex]`）と衝突する箇所

- `#` はコードではコメントの始まり．テキストの中ではただの文字にした
- `"` と `\` はテキストの中では文字．エスケープは無い
- `#{` は補間の始まり．テキストに `#{` そのものを書くには `{text("#{")}` のように穴で書く
- `{` `}` `<` `>` はテキストに書けない（E1501）．`{text(">")}` で書く
- 改行はテキストの一部で，文を区切らない
- `[lex.source]` では全角空白などはコードの中で認識できない文字だが，テキストの中では普通の文字として通る

推す答え：裸のテキストを認め，`#{}` で補間する．

- 文字列リテラルだけにすると，ほとんどの子が `{"…"}` になり，markup を書く意味が薄れる
- `#{}` は文字列の補間と同じ見た目で，テキスト（`text` に渡る `String`）と穴（要素などの値）の区別がそのまま見た目の区別になる

### 4. `<` の曖昧さ

試したこと

- lexer が「被演算子の始まりの位置」（直前の意味のある字句が被演算子を終えない，または文を区切る改行）で，直後が名前か `>` の `<` だけを markup の開始にした
- `ok_positions.emelx` の snapshot で，`a <b`，`if a<b { <p /> }`，`f(<p />, [<li>x</li>])`，`match` の腕，複数行のタグと穴を確かめた

結果

- 比較演算子とは衝突しない．`a <b` も `a<b` も比較のまま（直前が名前）
- 型引数は `[]` なので，ここは衝突しない
- 衝突は行の継続（`[lex.continuation]` の規則 1）に 1 か所ある．`.emel` では

  ```emel
  x = a
    <b
  ```

  が `x = a < b` に継続する．`.emelx` では 2 行目が markup の文になる．`emela fmt` はこの `.emel` を `a < b` の 1 行に整形する（確かめた）ので，整形済みのコードでは起きない．空白のある `< b` は `.emelx` でも従来どおり継続する
- タグの中の改行は継続の改行として扱い，穴の `{}` は `(` と同じく改行を継続させる．markup の途中で文が切れることはない

推す答え：この規則でよい．仕様には「行頭の `<` の直後に空白を置かない書き方は，`.emelx` では markup の開始になる」を `[lex.continuation]` の例外として書く．

### 5. 属性名の `-`

試したこと：lexer は `-` 入りの名前を 1 つの字句として読み，validation で E1503 を出して `aria_pressed` と書くよう help を付けた．

推す答え：`-` を認めない．

- 属性名はそのまま fn の引数名になる（`[fn.args]`）．`-` を `_` に読み替えると，同じ引数に綴りが 2 つでき，検索や名前の変更が効かなくなる
- AntiWebUI が先で，HTML の属性名に合わせる理由が無い

### 6. 子が 0 個，自己終了タグ，fragment

試したこと

- `<br />` は `children` を渡さない．`<p></p>` は `children: []`
- `<br></br>` は「`br` に `children` という引数は無い」（E3103），`children` を取る要素に `<div />` と書くと引数の数の誤り（E3101）
- `<>…</>` は `fragment(children: [...])`．html_text の例で使った

推す答え：上のとおり．

- 自己終了タグと空の要素を区別すると，子を取らない要素（void 要素）を型で表せる．間違えると型のエラーになる
- fragment を名前 `fragment` の呼び出しにすると，複数の根をどう扱うかはライブラリが決められる．コンパイラは型を知らなくてよい

### 7. `main.emelx` と `lib.emelx`，test root

試したこと（プロジェクトを作って `emela run`，`check`，`test` を実行）

- `src/main.emelx` を entry にして `run` できた
- `main` が無く `src/lib.emelx` だけのとき，ライブラリだけのプロジェクトとして `check` が通った
- `src/lib.emel` と `src/lib.emelx` を両方置くと E2003（同じモジュール `Lib`）
- `test/view_test.emelx` の `@test` が `emela test` で通った
- 単一ファイル（`emela run examples/counter/main.emelx`）も動く

推す答え：どれも認める．`.emelx` はモジュールとしては `.emel` と同じに扱い，違うのは markup を書けることだけにする．test root の予約名（`main`，`lib`）はモジュール名で決まるので，`.emelx` にもそのまま効く．

残った穴

- `emela-pome` の `lock.rs` は `@external` を持つファイルを `.emel` だけから集める．`.emelx` に `@external` を書くと lock に載らない．今回は直していない

### 8. `emela fmt` と LSP

試したこと

- `check`，`build`，`run`，`test` は pipeline を通るので，`.emelx` を markup として読む
- LSP の診断も pipeline を通るので正しい
- `emela fmt` は `.emelx` を整形しない．ファイルを直接渡すと，構文エラーがあればそれを，無ければ「`.emelx` の整形は未対応」を返す．ディレクトリを渡したときは，今までどおり `.emel` だけを拾う
- IDE の機能のうち，ファイルのパスが分かる箇所（code action，hover の doc，シグネチャの表示）は `parse_path` で markup として読み直すようにした

結果

- 任意の入力で落ちない（`parse_markup` の無損失を proptest で確かめた）
- document symbol，folding，inlay hint，補完の import 読み，`emela doc`，document link はまだ `parse` で読み直す．markup の中で木がずれるが，落ちはしない
- エディタの設定（`editors/` の VS Code，Zed，Sublime，tree-sitter）はどれも拡張子 `emel` だけを結び付けている．触っていない

推す答え：実験としては「parse して落ちない」と「診断が正しい」で足りる．次に要るのは fmt の printer に markup のノードを足すこと．IDE の残りは，テキストだけを受け取る関数にパスを渡すように変えれば揃う．

## 言語側で見つかったこと（markup に限らない）

- 引数の既定値が無い．要素の fn は書かれうる属性をすべて必須で持つしかなく，`<div>` と `<div class="x">` を同じ fn で受けられない．実用の UI ライブラリには既定値（または属性をまとめた record と更新構文）が要る．proposal にするなら一番先
- effect 集合を型引数に取る型が自分を参照できない．`enum Node[R] { Element(children: List[fn() -> Node[R] uses { R }]) }` は "not supported yet: type parameters used both as a type and in `use`"．`emela-types` の `decl_sets` の固定点が，まだ分からない型への引数を「型」として数え始めるため．counter の例は木をやめ，平らな `List[Item[R]]` で回避した．そのため mount のときにテキストの thunk を 2 回評価している
- handler の型引数を書かないと，body の中の別の使い方から推論される．counter で `with Watched(name: "count")` と書いたら `S` が `Log` に推論され，host 自身の `State[Log]` の読み書きを横取りした．`Watched[Int](name: "count")` と書いて直った．エラーにならないので気付きにくい
- `escape` と `handler` は予約語で，ローカル変数や fn の名前に使えない．HTML 由来のタグ名のうち予約語と同じもの（`type`，`match` など）は要素の fn にできず，E1503 になる

## うまくいかなかったこと

- 最初の counter は `Node[R]` の木で書いて，上の型の制約に当たった
- `Watched` の型引数の推論で，読みの追跡がすべての項目に付いて全部描き直された（上のとおり）
- `loop serve(root:)` の形を誤って書いて構文エラーになった．再帰の fn に書き換えた（markup とは無関係）

## 次にやるなら

- 引数の既定値の proposal（markup の実用に必須）
- effect 集合を型引数に取る型の再帰を型検査で認める（`decl_sets` の固定点を楽観側から始める）
- `emela fmt` の markup 対応
- `text`，`fragment`，`children` の 3 つの名前を仕様に書くか，import で別名を付けられるようにするか決める．今はコンパイラがこの 3 つの名前だけは知っている
- AntiWebUI との接続（この実験の範囲外）

# 部品の形（Calyx.component）

2026-12-16．`Calyx.component(初期値, || markup)` で状態を持つ部品を書き，入れ子と unmount を確かめる．

## 結論（部品の形）

- `Calyx.component(初期値, || markup)` は今の言語で成り立つ．部品を「親の task の中で動く子の task」にし，`State.run` を子の task の外へ出さなければ `[effect.escape]` に当たらない．書き手は `State.run`，`Watched`，`mount` を書かない
- 入れ子，親から子への引数，状態を持たない部品，`<show>` で外したときの状態の破棄と処理の中断，`Deferred` で自分から閉じる部品（`Calyx.closable`），どれも動いた（`examples/calyx`，テスト `runtime::markup::calyx_components_hold_state_and_end`）
- コンパイラの誤りを 2 つ見つけて直した．どちらも markup とは関係なく，単独の fix にできる
  - 型検査：`use` の引数を持つ関数型の値を closure が捕まえると E4405 になる（節 2）
  - 最適化：effect 集合の型引数を持つ field の値を `ceval` が置き換えずに書き戻し，`emela run` が panic する（節 6）
- 言語側の問題として残ったもの
  - 親と子の状態の型が同じだと，親が渡した thunk が子の状態を読む．effect alias が呼ばれた側で解決されるため．型検査は通り，警告も出ない（節 4）
  - 部品が使う effect（`Clock` など）を，部品の fn の型に `Node[{ Clock, R }]` と書き，根までの部品すべてに書くことになる（節 6）
  - 名前で与えた capability を `use` の引数に渡す書き方が，非推奨の `use E` しかない（節 2）

## 1. 素直な component は通らない（原因：`[effect.escape]`）

書いたもの（State.run の中で body を 1 回呼び，できた Node を返す）

```emel
pub fn component[M, R](init: M, body: fn() -> Node[R] fails {} uses { State[M], R })
  -> Node[R] uses { Watch, R } {
  (node, _) = State.run(init, || {
    with Watched[M](name: "model") { body() }
  })
  node
}
```

結果

- `Calyx` と `Counter` の check は通る．`counter()` を呼んだ `main` で E4301「effect `State[Model]` is not provided in `main`」になる
- 原因は `[effect.escape]`．返す Node の中の thunk（`Count: #{m.get().count}` や `on_click`）は `State[Model]` を使う．その thunk は host が後で再実行するので，`State.run` が終わった後まで生きる．`State.run` が与える `State[Model]` は，body の外へは持ち出せない
- 型検査はこれを E4405 としてではなく，`R` に `State[Model]` を含めて外へ流し，最後に呼び出し側の E4301 として報告した．`R` が集合の変数のまま `State.run` の検査を通るため．診断としては E4405 を `component` の中で出す方が分かりやすい（仕様の「result type contains the name E」を，推論後の `R` についても確かめる必要がある）
- 型の制限（Node[R] の自己参照）でも `[task.group]` でもない．「部品は 1 回呼んで値を返す」形そのものが，状態を持つ部品と両立しない

この結果から，部品は前回の protos のとおり「mount の間返らない fn」でなければならない．`component` は値を返す前に `State.run` を抜けてはいけない．次の節で，部品ごとに task を立て，その task の中で `State.run` を回し続ける形を試す．

## 2. component を足した（TASK-2 の 1）

場所は `examples/calyx/calyx.emel`（モジュール `Calyx`）．前の `examples/counter/ui.emel` は既存のテストが使っているので残した．

形

- `component(init, body)` が返す Node は `Mount` の項目 1 つだけを持つ．`Mount` は「slot の番号とイベントの Queue を受けて，外されるまで返らない closure」
- 親は描くときに `Mount` を見つけると，その子を自分の task として動かす．子の closure の中で `State.run(init, ...)` と `Watched` を開き，body を呼び，描いてイベントを待ち続ける．body の closure は子の task の外へ出ない．だから `[effect.escape]` に当たらない
- `component` の型は `component[M, R](init: M, body: fn() -> Node[{ State[M], R }] fails {} uses { State[M], R }) -> Node[R]`．返り値の型から `State[M]` が消える．書き手が書くのは `Calyx.component(Model(count: 0), || { m <- State[Model] ... })` だけ
- イベントは木を下る．host は根の部品の Queue に送り，各部品は受けたイベントを子の Queue へそのまま渡し，自分宛て（`Clicked(slot, i)`）だけを処理する
- 状態への書き込みは `Watched` → `Recorder` がその場で `Wrote(name)` を根に送る．どの部品も，その名前を読んだテキストだけを描き直す．どこで書いたか（子が親の状態を書いた場合も）によらず描き直しが届く
- 画面は `State[Screen]`．部品ごとの絵を持ち，子は絵の中の slot として現れる．host（`play`）は `TestClock` で眠り，全部の task が待ちに入ったときだけ起きて画面を出す．これでイベントごとの出力が決まった順になる
- 状態の名前は部品ごとに `model of <slot>` にした．`Model` という型名は部品ごとに違っても，名前で区別しないと描き直しが混ざる

通らなかった箇所と原因

- 型検査の誤り（言語の規則ではない）．`fn(use Queue[Event]) -> ()` のように `use` の引数を持つ関数型の値を closure が捕まえると，その関数型が束縛している集合まで closure の R に入り，E4405「a function of a quantified type cannot return what it receives」になった．`[type.rules]` では，この集合は関数型で束縛されていて，値が持つ capability ではない
  - 再現：`fn relay[S](c: use Counter, own: fn(use Counter) -> Int uses { S }) -> Int uses { S } { later(|| own(c)) }`
  - 直した．`emela-types` の `caps_in`（捕まえた値の型から capability を集める関数）が `CapId::Quant` を集めないようにした．テスト `capabilities::capturing_a_function_of_a_quantified_type` を足した．main に戻すなら単独の fix の PR にできる
- 名前で与えた capability を `use` の引数に渡す書き方が，非推奨の `use Queue[Event]` しかない．help が勧める `x <- Queue[Event]`（effect alias は値ではない，E4404）も名前付きの item（名前で与えなくなる）も代わりにならない．根の Queue を名前付きの item にし，それを持つ handler（`Recorder(root: use Queue[Event])`）を通して送る形に変えて回避した

実行結果（`emela run examples/calyx/main.emelx`）

```text
mount:
  mounted #0
  [column [label Count: 0 ] [button #0.0 +1 ] ]
click #0.0:
  [column [label Count: 1 ] [button #0.0 +1 ] ]
```

## 3. counter を Model と component で書き直した（TASK-2 の 2）

`examples/calyx/counter.emelx`（モジュール `Counter`）．

```emel
type Model(count: Int)

pub fn counter[R](
  name: fn() -> String fails {} uses { R },
  step: fn() -> Int fails {} uses { R },
) -> Node[R] {
  Calyx.component(Model(count: 0), || {
    m <- State[Model]
    <row>
      <label>#{name()}: #{m.get().count}</label>
      <button on_click={|| add(step())}>+#{step()}</button>
      <button on_click={if m.get().count < 3 { increment } else { reset }}>
        #{if m.get().count < 3 { "+1" } else { "reset" }}
      </button>
    </row>
  })
}
```

結果

- 動いた．書き手のコードに `State.run`，`Watched`，`mount` は出てこない．`increment` と `reset` は `uses { State[Model] }` のただの fn のまま
- 部品の fn の型は `fn counter[R](...) -> Node[R]`．`uses` が要らない．body は `component` の中で子の task が呼ぶので，`counter(...)` を呼んだ時点では何も走らない

踏んだこと

- `m.update(|x| Model(count: x.count + step()))` は E4301（`expected uses {}, found uses { R }`）．`update` に渡す関数は pure（`[effect.state]`）なので，親から来た `step()` を中で呼べない．`|| add(step())` と外で読んでから渡した．言語の規則どおりで，markup とは関係ない

実行結果

```text
== counter
mount:
  mounted #0
  [row [label n: 0 ] [button #0.0 +2 ] [button #0.1 +1 ] ]
click #0.0:
  [row [label n: 2 ] [button #0.0 +2 ] [button #0.1 +1 ] ]
click #0.1:
  [row [label n: 3 ] [button #0.0 +2 ] [button #0.1 reset ] ]
click #0.1:
  [row [label n: 0 ] [button #0.0 +2 ] [button #0.1 +1 ] ]
```

## 4. 入れ子（TASK-2 の 3）

`main.emelx` の `page`．自分の `type Page(step: Int)` を持つ親の markup に `<counter name={"a"} step={p.get().step} />` と `name={"b"}` を置いた．

結果：動いた．

- 2 つの counter は別々の状態を持つ．`#1.0` を押しても b は 0 のまま，`#2.0` を 2 回押しても a は 1 のまま
- 親の状態と子の状態は混ざらない．親の `step+1` で親の `step` だけが変わり，子の count はそのまま
- 親が子に引数を渡せる．親の step を 2 にすると，両方の子のボタンの字が `+2` に描き直され，次のクリックで 2 ずつ増える．子が親の状態を読むと `model of 0` を読んだと記録されるので，親の書き込みで子のテキストが描き直される

```text
== nested
mount:
  mounted #0
  mounted #1
  mounted #2
  [column [label step 1 ] [button #0.0 step+1 ] [row [label a: 0 ] [button #1.0 +1 ] [button #1.1 +1 ] ] [row [label b: 0 ] [button #2.0 +1 ] [button #2.1 +1 ] ] ]
click #1.0:
  [... [row [label a: 1 ] ...] [row [label b: 0 ] ...] ]
click #2.0:  （2 回）
  [... [row [label a: 1 ] ...] [row [label b: 2 ] ...] ]
click #0.0:
  [column [label step 2 ] [button #0.0 step+1 ] [row [label a: 1 ] [button #1.0 +2 ] [button #1.1 +1 ] ] [row [label b: 2 ] [button #2.0 +2 ] [button #2.1 +1 ] ] ]
click #1.0:
  [... [row [label a: 3 ] [button #1.0 +2 ] [button #1.1 reset ] ] ...]
```

### 親と子の状態の型が同じだと混ざる（原因：effect alias は呼ばれた側で解決される）

`counter.emelx` の `outer`．`State[Model]` を持つ部品が，同じ `Model` を持つ counter に `step={m.get().count + 1}` を渡す．

```text
== same type
click #0.0:  outer: 1，inner のボタンは +1 のまま（描き直されない）
click #1.0:  inner: 1，ボタンは +2
click #1.0:  inner: 3，ボタンは +4
```

- 期待は「inner は outer の count + 1 = 2 ずつ増える」．実際は inner 自身の count + 1 ずつ増えた．親が書いた `m.get()` が子の状態を読んでいる
- 原因は `[effect.escape]` の最後の項．`m <- State[Model]` の `m` は effect alias で capability ではない．alias を捕まえた closure の R には `State[Model]` が入り，呼んだ側の handler が与える．`step` の thunk は子の task で，子の `State.run` と `Watched[Model]` の内側で呼ばれるので，子の状態を読む
- 型検査は通る．子の `State[Model]` も親が渡した thunk の R を満たすから．エラーも警告も出ない
- 型が違えば（`Page` と `Model`）内側に同じ effect が無いので，外の親の handler まで届いて正しく読める．上の `page` が動いたのはこのため
- `Calyx` の側では直せない．子の markup の closure も親の thunk も，同じ task の同じ handler の下で呼ばれる．名前付きの capability（`with m = ...`）にすれば字句で決まるが，body が返す Node の中の closure がそれを捕まえるので，body を `fn(use State[M]) -> Node[...]` の形にできない（受け取った集合は結果に入れられない，`[type.rules]`）

推す答え

- 「部品ごとに `type Model` を自分で定義する」という決めごとは，この混線を防ぐ役目も持つ．仕様か lint にするなら理由として書く
- それでも同じ部品を自分の中に置く形（木の表示など）では避けられない．proposal の候補は 2 つ
  - lint：effect alias を捕まえた closure が，同じ effect を名前で与える `with` の内側へ値として渡るときに警告する
  - markup の `{}` の中の式が，書かれた場所の capability を字句で捕まえる仕組み（例えば `State.run` が名前付きの capability を返し，それを捕まえた closure を `[effect.escape]` に反しない範囲で子に渡せる形）．今の言語には無い

## 5. 状態を持たない部品（TASK-2 の 4）

`counter.emelx` の `badge`．counter の markup から `<badge value={m.get().count * step()} />` で使う．

```emel
pub fn badge[R](value: fn() -> Int fails {} uses { R }) -> Node[R] uses { R } {
  <label>(#{value()})</label>
}
```

結果：動いた．

- `badge` は包み無しのただの fn．counter の task の中で，counter を描くときに 1 回呼ばれる．slot も task も持たない．返した項目は counter の項目の列にそのまま混ざる
- `value` の thunk は counter の状態（`model of 1`）と親の状態（`model of 0` の step）を両方読む．どちらが変わっても `(…)` だけが描き直される．`nested` の場面で，親の step を 2 にすると a の badge が `(1)` から `(2)` に，b が `(2)` から `(4)` になった
- 型の違い：状態を持たない部品は `-> Node[R] uses { R }`（描くときに子の thunk を呼ぶので）．状態を持つ部品は `-> Node[R]` で `uses` が無い（body を呼ぶのは子の task）．書き手から見ると「`uses { R }` があるかどうか」で，その fn が親の中で走るのか，自分の task で走るのかが分かる

## 6. 部品が画面から消えたとき（TASK-2 の 5）

`main.emelx` の `shelf` と `slow`．`shelf` は `<show visible={s.get().open}><slow /></show>` を持つ．`slow` の start ボタンは，状態を pending にして `clock.sleep(1000)` 待ち，count を 1 増やす．

足したもの（`calyx.emel`）

- 要素 `show(visible, children)`．子の項目を `When` と `EndWhen` で挟む．木ではなく平らな列のまま（`Node[R]` の自己参照を避けるため）
- `visible` の thunk も他のテキストと同じく読んだ名前を記録する．書き込みで値が変わったら，親が `Shown(slot)` か `Hidden(slot)` を根に送る
- 親は子ごとに，その子だけの `Task.Group` の中で子の task を動かす．`Hidden(slot)` が来たらその with を抜ける．with の出口で group が子の task を中断する（`[task.group]`，`[task.interrupt]`）．`Shown(slot)` が来たら新しい group と Queue で子をもう一度始める
- クリックの処理は部品ごとの `Task.Group`（`acts`）で task として動かす．待つ処理があっても部品はイベントを受け続けられ，pending を描ける．部品が中断されると，その `acts` の task も一緒に中断される
- 部品の始まりと終わりを `Alive(slot:)` handler の init と release で記録する

結果：全部動いた．

```text
== unmount
mount:
  mounted #0
  mounted #1
  [column [button #0.0 toggle ] [row [label slow: 0 ] [button #1.0 start ] ] ]
click #1.0:
  [... [row [label slow: 0 (pending) ] ...] ]
wait 2000ms:
  [... [row [label slow: 1 ] ...] ]          待つ処理は最後まで走る
click #1.0:
  [... [row [label slow: 1 (pending) ] ...] ]
click #0.0:
  unmounted #1                               Alive の release が走った
  [column [button #0.0 toggle ] ]
wait 2000ms:
  [column [button #0.0 toggle ] ]            sleep していた処理は中断され，書き込みは起きない
click #0.0:
  mounted #1
  [column [button #0.0 toggle ] [row [label slow: 0 ] [button #1.0 start ] ] ]   状態は捨てられ，初期値から
```

- 子の状態は捨てられた．もう一度出すと count は 0 から
- 子が待っていた処理（sleep 中の start）は中断された．2 秒待っても書き込みは起きず，落ちもしない
- 書き手は何もしていない．`<show>` で囲むだけで，中断と破棄は `[task.group]` の規則から出てくる

### 通らなかった箇所と原因：コンパイラの誤り（最適化 `ceval`）

- `slow` は `fn slow[R]() -> Node[{ Clock, R }]` と書く（body が `Clock` を使うので）．これで `emela run` が panic した．`lowering produced ill-typed IR (a compiler bug): ... list element of type Calyx.Item[{A}] after monomorphization`
- 言語の規則でも `[effect.escape]` でもない．`--no-opt` では起きない
- 再現は markup と関係なく小さい．suspend fn を持つ effect を集合に書いた型引数（`Node[{ Nap }]`）で，`Node(items: [])` を返す generic な fn を呼ぶ
- 原因：単相化の後のコンパイル時評価（`emela-core` の `opt/ceval.rs`）が，評価した値を式に書き戻すとき（`reify`），constructor の field の型に型引数が残っているかを `mentions_param` で調べる．`mentions_param` が effect 集合（`Type::Set`）の中の型引数を見ていなかったので，`List[Item[{R}]]` を宣言のまま書き戻していた．Console のような suspend しない effect では起きなかった．その理由（どの段で値が書き戻されずに済んでいるか）は確かめていない
- 直した．`mentions_param` が `Type::Set` の型引数を見るようにした（その値は書き戻さず，呼び出しのまま残す）．テスト `reduce::ceval::a_field_typed_with_a_set_parameter_is_not_written_back_unsubstituted` を足した（修正を外すと落ちることを確かめた）．これも単独の fix にできる

### 書き手の型に出てくるもの

- 部品が `Clock` などを使うと，部品の fn の型に `Node[{ Clock, R }]` と書く必要がある．使う側の部品（`shelf`）にも同じく書く．集合の型引数に「少なくとも Clock を含む」という制約を書く手段が無いので（`[type.effect-bound]` には `Immediate` しか無い），こう書くしかない．木が深くなると，葉で使った effect が根までの fn の型にすべて現れる

## 7. 部品が自分から閉じる形（TASK-2 の 6）

`main.emelx` の `inbox` と `notification`．

足したもの（`calyx.emel`）

- `closable(init, on_close, body)`．`component` と同じく部品を作る．中で `with Deferred[A]` を名前で与え，body を別の task で動かし，自分は `closed.await()` で理由を待つ．理由が入ったら `Task.Group` の with を抜けて body の task を中断し，状態を捨て，絵を消してから `on_close()(reason)` を呼ぶ
- `Calyx.close(reason)`．`uses { Deferred[A] }` のただの fn で，`Deferred` に理由を入れる
- 要素 `spawn(work)`．部品が mount されたときに `work` を部品の `acts` で task として始める．部品が中断されると一緒に中断される．時間切れはこれで書いた

```emel
fn notification[R](
  ms: fn() -> Int fails {} uses { R },
  on_close: fn() -> (fn(Reason) -> () fails {} uses { R }) fails {} uses { R },
) -> Node[{ Clock, R }] {
  Calyx.closable(Note(shown_for: 0), on_close, || {
    <row>
      <label>notice</label>
      <spawn work={|| expire(ms())} />
      <button on_click={|| Calyx.close(Dismissed)}>x</button>
    </row>
  })
}

fn expire(ms: Int) -> () uses { Clock, Deferred[Reason] } {
  clock <- Clock
  clock.sleep(ms)
  Calyx.close(Expired)
}
```

親は `<show visible={b.get().open}><notification ms={3000} on_close={|r| b.update(...)} /></show>`．`on_close` で自分の状態の `open` を False にし，理由を `last` に残す．

結果：動いた．

```text
== closes itself
mount:
  mounted #0
  mounted #1
  [column [label last: - ] [button #0.0 open ] [row [label notice ] [button #1.0 x ] ] ]
wait 1000ms:
  （変化なし）
click #1.0:                 x を押した
  unmounted #1
  [column [label last: dismissed ] [button #0.0 open ] ]
click #0.0:                 開き直す
  mounted #1
  [... [row [label notice ] [button #1.0 x ] ] ]
wait 5000ms:                3 秒で時間切れ
  unmounted #1
  [column [label last: expired ] [button #0.0 open ] ]
```

- 閉じる経路が 2 つ（時間切れとボタン）あっても，部品の後始末は `closable` の 1 か所（`Task.Group` の with の出口）だけ．TASK-2 の参考の形（`notification` を `Deferred` と `Task.Group` で書いたもの）を，そのまま `closable` の中に入れた形になった
- ボタンで閉じたとき，待っていた時間切れの task は `acts` の group ごと中断される
- 閉じたことを親に知らせるのは `on_close`（他の属性と同じく thunk）．親はそれで自分の状態を書き，`<show>` が子を外す．子が自分で消える仕組みと，親が外す仕組み（項目 5）は別々で，閉じた子は絵を消してから task を終える．その後に親から `Hidden` が届き，空の group を閉じる

型について

- body の型は `fn() -> Node[{ State[M], Deferred[A], R }] ...`．`Deferred[A]` を名前で与えているので，markup の中でただの fn `Calyx.close(Dismissed)` を呼べる．`close` を使う fn（`expire`）の型には `uses { Deferred[Reason] }` と出る
- `component` と `closable` の 2 つに分けた．`closable` は理由の型 `A` と `on_close` を持つので，1 つにまとめると閉じない部品にも書かせることになる

# 残った穴を埋める

2026-12-16．TASK-2 の後，最初の実験の「残った穴」と「次にやるなら」のうち，言語側の問題（引数の既定値，`Node[R]` の自己参照）を除いたものを埋める．

## 1. lock の `@external` に `.emelx` を載せる

- `emela-pome` の `lock::external_files` が `.emel` だけを見ていたので，`.emelx` に `@external` を書いても `Pome.lock` の `external` に載らなかった（最初の実験の問い 7 の「残った穴」）
- `.emelx` も見るようにした．テスト `lock::tests::lists_files_with_external` に `.emelx` の例を足した
- 走査は字句解析をせず行頭だけを見る．`.emelx` では markup のテキストの行が `@external` で始まっても数える．載せすぎる側に倒れるだけで，載せ漏れは起きない

## 2. IDE の機能をすべて `.emelx` を markup として読ませる

- 最初の実験では，document symbol，folding，selection range，inlay hint，補完の import 読み，quick fix，`emela doc`，document link がまだ `parse` で読み直していた（問い 8）．markup の中の `#` をコメントと読むなど，木がずれていた
- どれもファイルのパスを受け取り `parse_path` で読むようにした．テキストだけを受け取っていた公開関数（`folding_ranges`，`selection_ranges`，`document_symbols`）は引数にパスを足し，LSP の呼び出し側でパスを渡す
- テスト `ide::navigation::emelx_text_is_not_a_comment`．同じテキストを `.emel` として読むと `# one` `# two` がコメントの fold になり，`.emelx` として読むとならない．markup の後の fn も document symbol に出る
- `parse` が残るのは core の読み込み（`parse_core`，core は `.emel` だけ）とテストだけ

## 3. `emela fmt` で markup を整形する

最初の実験の問い 8 で「次に要る」とした，fmt の printer の markup 対応．

整形の規則（`crates/emela-fmt/src/printer/markup.rs`）

- 開きタグは 1 行（`<p class="a" on_click={f}>`）．入らなければ属性を 1 行に 1 つ並べ，`>` や `/>` を行頭に置く．属性の無いタグは折り返さない
- 子のテキストに改行が無い要素は，タグと同じ行のまま
- 子のテキストに改行がある要素は，元の改行の位置だけで行を分け，各行を 1 段深くインデントし直す．開きタグの直後と閉じタグの直前の改行は，元にあったときだけ置く
- `{}` の中は普通の式として整形する．`<p>{\n a\n + b\n}</p>` は `<p>{a + b}</p>` になる
- 改行を足さない理由：テキストの値は，改行を含む空白だけが詰められ（両端では消え，途中では空白 1 つ），改行を含まない空白はそのまま残る．テキストの隣に改行を足すと値が変わる（`<p>a <b/></p>` の `a ` が `a` になる）．元の改行を動かすことと，改行の後のインデントを変えることだけが値を変えない
- タグの中にはコメントを書けない（E1501）が，`{}` の中には書ける．コメントを含む要素は元のとおりに出し，行頭のインデントだけを直す．元の verbatim のままだと，整形するたびにインデントが 2 ずつ増えた

整形が意味を変えないことの確かめ方

- fmt はもともと，出力を構文解析し直して token の列（空白を除く）を入力と比べ，違えば書き換えをやめる．markup のテキストは token の文字列ではなく値で比べるようにした．値を決める関数 `normalize_markup_text` を emela-resolve から emela-syntax に移し，脱糖と fmt の両方から使う
- テスト：`test_data/markup.emelx` を幅 100，80，…，1 で整形し，冪等であること，token とコメントが変わらないことを確かめる（`markup_snapshots`）．`markup_text_keeps_its_value`（幅 10 でもテキストの隣で折り返さない），fmt コマンドの `emelx_files_are_formatted_with_markup`

コマンド

- `emela fmt` はディレクトリを渡されたとき `.emelx` も拾う．ファイルを直接渡したときも整形する．「`.emelx` の整形は未対応」の診断は消した
- 例の `.emelx` と `.emel` を整形した．markup の部分はほとんど変わらなかった

残したこと

- markup の子の間の空行は消える．テキストの値は変わらないが，書き手が置いた区切りは残らない
- コメントを含む要素の中に複数行の文字列（`"""`）がある場合．インデントが整形済みのファイルでは変わらないことを確かめた（`if` の中の要素で試し，出力は入力と同じ）．元のインデントが整形後とずれているファイルでは，削って足し直す量が違って文字列の値が変わりうる．その場合は検証で止まり，ファイルは書き換えられないはずだが，試していない

# 言語側の壁を実装する

2026-12-16．ここまでで「言語側の問題」として残したものを，このフォークの上で実装する．`spec/` は書き換えないので，仕様に書くべきことはここに書く．

## 1. effect 集合を型引数に取る型が自分を参照できる

`enum Node[R] { Element(children: List[fn() -> Node[R] fails {} uses { R }]) }` が "not supported yet: type parameters used both as a type and in `use`" になっていた件．

原因

- 型や enum の宣言の型引数が「集合」か「普通の型」かは，field の型のどこに書かれたかで決まる（9.2）．他の宣言に型引数として渡したときは，その宣言の型引数の種類に従う（`type Server[E](h: Handler[E, {}])`）．これを `emela-types` の `decl_sets` が固定点で決める
- 固定点は悲観的に始まっていた．まだ種類が決まっていない宣言（自分自身を含む）に渡した `R` を「普通の型として書かれた」と数え，一度そう決まると，後で `uses { R }` を見ても戻らない

直したこと

- 最初の一巡を楽観的にした．まだ決まっていない宣言に渡した裸の型引数は，型とも集合とも数えない．その後の繰り返しで，決まった種類に従って数える
- `Node[R]` の `R` は `uses { R }` から集合に決まり，自分への `Node[R]` も集合の引数として通る．`type Boxed[A](value: A, next: Option[Boxed[A]])` の `A` は今までどおり普通の型
- テスト `effects::declaration_sets::a_declaration_passes_its_set_to_itself`．木を描く `render[R](node: Node[R]) -> String uses { R }` を，`State` を読む葉で JS，native，WASM の 3 つの target で実行して確かめた

仕様に書くこと（`[type.rules]` か 9.2 の宣言の型引数の項）

- 宣言の型引数の種類は，宣言どうしの参照について最大の固定点で決める．自分や互いを参照する宣言に渡した型引数は，他の場所の書き方で種類が決まる

Calyx への効き目

- `Node[R]` を木で書けるようになった．今の `examples/calyx` は平らな項目の列のままにしてある．木に直すと，最初の実験で書いた「mount のときにテキストの thunk を 2 回評価する」回避が要らなくなる

## 2. 引数の既定値

`fn connect(host: String, port: Int = 5432, tls: Bool = False)`．最初の実験で「proposal にするなら一番先」とした件．

決めた意味

- 既定値を書けるのは top-level の fn の引数だけ．局所 fn，操作，handler の fn などに書くと E2115（仮の番号，付録 A の E21xx で空いているもの）．無名関数の引数は別の文法なので構文エラーになる
- 既定値は呼び出しのたびに評価する．評価する場所は呼び出し側だが，名前は fn の定義側のモジュールで解決する
- 既定値は他の引数を参照できない（E2101）．effect を使えず失敗もしない（`uses {}`，`fails {}`．使うと E4301）．fn の型引数は使える（`more: List[A] = []`，`f: fn() -> String fails {} uses { R } = || "hey"`）
- 引数を渡す規則（6.2）はそのまま．位置で渡さなかった引数を名前で渡せる．既定値の無い引数が後ろにあれば，名前で渡す
- 既定値が補われるのは，callee が fn の名前で書かれた呼び出し（`f(...)`，`M.f(...)`，markup の脱糖）だけ．関数値には引数名が無いので（6.2），補われない

実装

- parser：fn の引数に `= expr` を足した．AST に `Param::default_value`
- resolve：既定値ごとに隠れた fn `f$name` を作る．型引数は元の fn と同じ構文から作り直し，戻り値は引数の型，本体は既定値．呼び出しを lower するとき，callee が既定値を持つ fn で，その引数が位置でも名前でも渡されていなければ，`name: f$name()` を足す
- 型検査と codegen は変えていない．どちらにも普通の名前付き引数と普通の fn の呼び出しとして見える．`$` は Emela の名前に現れないので衝突しない
- fmt は `port: Int = 5432` と書く（変更なし）

テスト

- `runtime::markup::default_values_fill_missing_arguments`（位置，名前，型引数，effect 集合を持つ関数型の既定値）
- `runtime::markup::default_values_are_checked`（E2115 が 2 つ，E2101，E4301）

Calyx への効き目

- `column`，`row`，`label` に `class: fn() -> String fails {} uses { R } = || ""` を足した．`<label>` も `<label class="last">` も同じ fn で受けられる（inbox の場面）．最初の実験で書いた「`<div>` と `<div class="x">` を同じ fn で受けられない」が解けた

仕様に書くこと（`[fn.args]` と `[fn.decl]`）

- 文法：`param = lower_name ":" type [ "=" expr ]`（top-level の fn だけ）
- 上の「決めた意味」の各項
- 既定値を変えることは引数名の変更と同じく公開 API の変更か．今は呼び出し側で評価するので，ライブラリを差し替えれば呼び出し側の値も変わる（再コンパイルが前提）

確かめていないこと

- LSP のシグネチャの表示と hover に既定値は出ない（見ていない）
- `emela doc` の出力に既定値は出ない（見ていない）

## 3. 親と子の状態の型が同じだと混ざる件に警告を出す（W4410）

言語の意味（effect alias を捕まえた closure は，呼ばれた場所の handler を使う．`[effect.escape]` の最後の項）は変えず，混ざる呼び出しに警告を出す．意味を変えて alias を字句で捕まえるようにする案は，`[effect.use]` と `[effect.escape]` の作りを崩すので採らなかった．

規則（`crates/emela-types/src/check/shadowing.rs`）

- fn G が引数の関数型の R に E を書き，自分の R には E を持たないとき，G はその引数に E を名前で与える（`[effect.escape]` の既存の規則）．このとき，その R にある集合の型引数 S について「G は S の中の E を自分の E で覆う」と記録する．`component` は body の `uses { State[M], R }` から，R の中の `State[M]` を覆う
- fn F の本体で G を呼び，G が覆う S の具体化に F 自身の集合の型引数 T が入るなら，F も T の中の（具体化した）E を覆う．`counter` は `component(Model(count: 0), ...)` を呼び，自分の R を渡すので，R の中の `State[Model]` を覆う．全 fn について固定点まで繰り返す
- G の呼び出しで，S の具体化が E そのもの（名前で，型引数まで同じ）を含めば W4410 を出す．capability（`with m = ...` で作ったもの）は名前で与えた E とは別なので数えない

結果

- `examples/calyx` で出るのは `outer` の `<counter name={"inner"} step={m.get().count + 1} />` の 1 か所だけ．`page` の `<counter>`（`Page` と `Model`）には出ない
- 既存のテスト（3000 件余り，警告の有無を確かめるものを含む）はすべてそのまま通った．標準ライブラリそのものに `emela check` をかけて確かめてはいない
- テスト `runtime::markup::an_effect_provided_again_inside_the_callee_is_warned`（同じ型で出て，違う型で出ない）．calyx のテストは W4410 が 1 つ出ることを確かめる形に変えた

```text
warning[W4410]: `State[Model]` used by these arguments is provided again inside `counter`
    ╭─[ counter.emelx:48:8 ]
 48 │       <counter name={"inner"} step={m.get().count + 1} />
   = help: the functions passed here that use `State[Model]` by name run where `counter` provides its own; give one of the two a type of its own, or pass the value instead of reading it there
```

限界

- 関数値（局所変数に入れた closure）を通した呼び出しは追わない．callee が名前で書かれた呼び出しだけを見る
- 「覆う」の記録は集合の型引数の単位．R に入った関数のうち実際に呼ばれるものがあるかは見ない．呼ばれないなら誤検知になる
- 型の別名や label（`[effect.label]`）で区別している場合は，型引数まで違うので出ない（正しい）

仕様に書くこと

- 警告の条件として上の規則を `[effect.escape]` の近くに置く．番号は仮に W4410

## 4. 名前で与えた capability を，effect alias で `use` の引数に渡す

部品の形の節 2 で踏んだ件．`with Queue[Event](capacity: 256)` で名前で与えた Queue を `start(0, ...)`（`use Queue[Event]` の引数）に渡す書き方が，非推奨の `use Queue[Event]` しかなかった．W4401 の help が勧める `x <- Queue[Event]` は，引数に書くと E4404 だった．

直したこと

- effect alias を，呼び出しの引数そのもの（`f(q)`，`f(q: q)`，`f(q:)`）として書いたときは E4404 を出さない．alias の参照はもともと `use E` と同じ HIR に lower されていたので，型検査はそのまま「名前 E の capability を `use E` の引数に渡す」として通る
- それ以外の場所（`x = q`，`[q]`，`"#{q}"`，`q` を返す）は今までどおり E4404
- `use` でない引数に渡すと，resolve では止めず，型検査の E3001（`expected Int, found use Logger`）になる

テスト

- `runtime::markup::an_effect_alias_is_passed_as_an_argument`（位置，省略形 `drain(q:)`，`x = q` の E4404）
- 既存の snapshot 3 つ（`effect_alias_diagnostics`，`bound_item_diagnostics`，resolve の `effect_alias_misuse`）から，引数に書いた alias の E4404 が消えた．どれも今回変えた挙動そのもの

仕様に書くこと（`[effect.use]`）

- effect alias は，操作の receiver に加えて，呼び出しの引数として書ける．値は名前 E の capability（`use E` を式に書いたときと同じ）
- W4401 の「`x <- E` と書く」という help が，引数に渡す場合にも当てはまるようになる

Calyx への効き目

- `play` は，根の Queue を名前付きの item にして `Recorder(root:)` に持たせる回避をしている．今なら名前で与えて `events <- Queue[Event]` を `start(0, events)` に渡せる．例は回避の形のまま残してある

## 5. 部品が使う effect を根まで書く件（実装しなかった）

`fn slow[R]() -> Node[{ Clock, R }]` のように，部品が使う effect を部品の fn の型に書き，その部品を置く部品にも書く必要がある件．

試したこと

- 型注釈を省いて推論させた（`fn slow() { Calyx.component(...) }`）．`slow` は `Node[{ Clock }]` と閉じた集合に推論され，`shelf` の中（`Node[{ State[Shelf], Clock }]` が要る）で E4301 になった
- markup と関係ない小さな例でも同じ．`fn ticking() { wrap(|| t.tick()) }` は `Box[{ Tick }]` に推論され，`Box[{ Tock, R }]` を取る fn に渡せない．`fn ticking[R]() -> Box[{ Tick, R }]` と書けば通る

原因

- 無名関数の R を，期待された関数型の集合変数（`fn() -> () uses { R }` の R）に入れるとき，推論は集合変数を見つかった集合そのもの（`{ Tick }`）に固定する．「少なくとも Tick を含み，残りは呼び出し側が決める」という開いた形（`{ Tick | ρ }`）を残さない．一般化（`generalize`）は残った集合変数を型引数にするが，この時点で変数はもう閉じている
- 型引数の制約にも「少なくとも E を含む」と書く手段が無い（`[type.effect-bound]` には `Immediate` しか無い）

実装しなかった理由

- 推論の解き方を変えると，型注釈の無い fn の推論結果と表示が広く変わる．影響を見積もってから proposal にする方がよい
- 書けば通る．書く量が増えるだけで，できないことは無い

proposal の候補

- 集合変数を下限だけから解くときに，残りを表す新しい集合変数を付けて開いたままにする．型注釈の無い部品の fn が `∀R. fn() -> Node[{ Clock, R }]` に推論される
- あるいは，名前を付けない集合の型引数を書く構文（`Node[{ Clock, .. }]`）．型引数の宣言を省けるだけで，書く場所は減らない

# Calyx を書き直し，JS の DOM に描く

2026-12-16．言語側の壁を外した後で Calyx を書き直し，JS ターゲットのブラウザで動く UI にした．AntiWebUI の一歩手前として，「部品は 1 回だけ走り，変わる箇所の closure だけを再実行する」を本物の DOM の上で確かめる．

## 動かし方

- Node.js で台本を流す：`emela run experiments/emelx/examples/calyx/main.emelx`．クリックの台本を流し，各手順の後のページを HTML で出す（テスト `runtime::markup::calyx_components_hold_state_and_end`）
- ブラウザ：`experiments/emelx/examples/calyx` で `emela build main.emelx` し，そのディレクトリを静的に配信して `index.html` を開く（例：`python3 -m http.server`）．`index.html` は `target/emela/js/main.mjs` の `start` を呼ぶ

## 形

- `Node[R]` を木にした（`Element`，`Text`，`Fragment`，`Mount`，`Show`，`Spawn`）．言語側の壁 1 を外したので書けた．要素の fn（`div`，`p`，`button`，`column` など）は子を走らせないただの constructor で，`uses { R }` が要らない．`class` と `children` は既定値で省ける（壁 2）
- 描画は effect `Dom` を通す．handler `JsDom` が `dom.mjs` を呼ぶ．`dom.mjs` は `document` があれば本物の DOM を，無ければ（Node.js）HTML として自分を出す小さな DOM を使う．Emela の側は同じ
- 部品ごとの task，イベントを根から木へ流す作り，`<show>` での中断と破棄，`closable` は前と同じ．部品は自分の箱（`<calyx-slot>`，CSS で `display: contents`）に描き，外されるとき `Alive` の release が箱を空にする
- 再実行するのは 3 種類だけ：テキストの子，`class`，`<show>` の `visible`．どれも読んだ状態の名前を覚え，その名前への `Wrote` が来たら closure を走らせ直して DOM の 1 か所（`set_text`，`set_class`，`hidden`）だけを直す
- クリック：`dom.listen(el, slot * 1000 + index)` で DOM の listener を付け，JS の側の列に積む．Emela の task が `suspend fn next_event()`（JS では Promise）で 1 つずつ受け取り，根の Queue に `Clicked(slot, index)` として入れる
- 根の Queue は名前で与え，`events <- Queue[Event]` を `start(0, dom.root(), events)` に渡す（壁 4 を外したので書けた）．`Recorder` は名前で Queue を使う

## 確かめたこと

Node.js の台本（前の 5 つの場面と同じ）：同じ振る舞いを HTML で再現した．

```text
click #0.0:
  unmounted #1
  <div><div class="column"><button data-click="0.0">toggle</button></div></div>
wait 2000ms:
  <div><div class="column"><button data-click="0.0">toggle</button></div></div>
click #0.0:
  mounted #1
  <div><div class="column"><button data-click="0.0">toggle</button><div class="row"><label>slow: 0</label><button data-click="1.0">start</button></div></div></div>
```

ブラウザ（terminal-browser の Chromium で `index.html` を開き，ボタンを JS から click して `innerText` を読んだ）

- 全部の例（page，outer，shelf，inbox）を 1 ページに描いた
- `step+1` で 2 つの counter のボタンが `+2`，`+3` と描き直され，`+3` を押すと count が 3 ずつ増え，`(9)` `(18)` の badge も追う
- `start` で `slow: 0 (pending)`，1 秒後（実時間，`SystemClock`）に `slow: 1`．pending 中に `toggle` で隠すと，1 秒待っても何も起きず，出し直すと `slow: 0`（状態は捨てられ，処理は中断された）
- 通知は 3 秒で `last: expired`．`open` の直後に `x` を押すと `last: dismissed`
- ブラウザのコンソールにエラーは出なかった

## AntiWebUI までに足りないもの

- 要素の子は描いたときに決まる．並びが変わるリスト（todo の一覧など）を描けない．`{if c { <a/> } else { <b/> }}` も最初の形のまま．`<show>` か，部品で包む必要がある．次に要るのは，キー付きの一覧（`<each items={...} key={...}>`）と，再実行で子の木を差し替える仕組み
- イベントはクリックだけ．入力（`input` の値）や，イベントの値（座標，キー）を Emela に渡す形がまだない
- イベントは全部の部品を通る（根から木へ放送）．部品が多いと遅い．slot から部品への道を host が持てば直接届けられる
- イベントのコード `slot * 1000 + index` は仮．1 つの部品のボタンが 1000 を超えると壊れる
- テキストの再実行は「読んだ状態の名前」の単位．1 つの状態の一部だけが変わっても，その状態を読んだテキストはすべて走り直す
- 部品の型に `Node[{ Clock, R }]` と書く必要は残っている（壁 5）

# 推論で集合を開いたまま残す（壁 5，TASK-3B）

2026-12-16．言語側の壁 5 を実装で試す．

## 1. どこで集合変数が閉じるか

結論：前のセッションの見立ては半分正しい．閉じるのは unify のときではなく，集合の制約を解くとき（`crates/emela-types/src/body/errors.rs` の `solve_round`）．

再現（scratchpad の小さな例）

```emel
type Box[R](run: fn() -> () fails {} uses { R })
fn wrap[R](f: fn() -> () fails {} uses { R }) -> Box[R] { Box(run: f) }
fn ticking() { wrap(|| { t <- Tick; t.tick() }) }
fn both[R](b: Box[{ Tock, R }]) -> () uses { Tock, R } { b.run() }
// main: both(ticking()) → E4301 expected `uses { Tick }`, found `uses { Tick, Tock }`
```

流れ

- `wrap` を参照すると R が新しい集合変数 ρ になる．無名関数の型は `fn() uses { λ }`，λ ⊇ { Tick }
- 無名関数を `fn() uses { ρ }` の引数に置く unify は，集合を等しくせず包含の制約 λ ⊆ ρ を積むだけ（`InferCtx::buffer_rows`）．ここでは ρ はまだ開いている
- `ticking` の型は `fn() -> Box[{ ρ }]` のまま `pending` に入る
- `solve_round` は，定義の型の中で負の位置（関数型の引数の集合．名前付きの型の型引数の中は両方の位置として数える）にある集合変数のうち，下限も上限も無いものだけを `solution[v] = { v }` として残し，一般化させる．ρ は Box の型引数の中なので負の位置に数えられるが，下限 { Tick } を持つので外れ，最小解 { Tick } に固定される
- `finish` の `generalize_bounded` は `resolve` した型を一般化する．ρ はもう { Tick } に置き換わっているので型引数にならない．結果 `fn ticking() -> Box[{ Tick }]`
- モジュール冒頭の doc にも「下限を持つ負の位置の集合変数は一般化しない．最も一般的な型にならない（近似）」と書いてある．壁 5 はこの近似そのもの

型引数の制約に「少なくとも E を含む」を書く手段が無い件（`[type.effect-bound]`）は，この形では要らない．`{ Tick, R }` と開いた集合を返せば，Tick を含むことは型の形で表せる

## 2. 下限だけの集合変数を開いたまま残す

結論：実装した．`fn ticking() { wrap(...) }` は `∀ R. fn() -> Box[{ Tick, R }]` に推論され，`both(ticking())` が通る．`emela-types` の既存の snapshot で変わったのは 1 か所だけで，変わった表示は正しい．

変えたこと（`body/errors.rs` の `solve_round`）

- 定義の型の負の位置（名前付きの型の型引数の中を含む）にある集合変数 v が下限を持つとき，上限が無ければ解を「下限 ∪ { v }」にする．残った v は `generalize_bounded` が今までどおり型引数（`R`，`E`）にする
- 上限は推移的に見る．v が w に流れ込み（v ⊆ w），w が閉じた集合に含まれるなら v も閉じる．これが無いと，`takes(|| b.run())`（`takes` は `uses { Tick }` の関数を取る）のような体で，開いた R が無名関数の集合に流れて E4301 になる
- 下限の無い集合変数の扱い（直接の上限が無ければ一般化）は変えていない
- capability の集合（`C`）は開かない．capability 型の値が記録する capability の集合で，呼び出し側が足すものではない．開くと `leaks: ∀ C, C1. fn() -> Pair` のように見えない型引数が増えるだけだった（試して戻した．snapshot 3 つ）
- 誤りの集合（E）も効果の集合（R）と同じに開く．同じ近似なので分ける理由が無い

snapshot の変わり方（`cargo gc test -p emela-types`）

- 変わったのは `effects::declaration_sets::declaration_sets` の 1 行だけ
  - 前：`db_handler: fn() -> Handler[{}, Db]`
  - 後：`db_handler: ∀ E, R. fn() -> Handler[E, { Db, R }]`
  - 正しい．`Handler(run: |req| ...)` の無名関数は何も失敗せず `Db` だけを使うので，どの E でも，`Db` に何を足した R でも置ける．同じ snapshot の `inferred: fn(Request) -> Response uses { Db }`（`serve(db_handler(), req)`）は変わらない．呼び出し側で E と R が新しい変数になり，空に解ける
- テストを足した：`effects::declaration_sets::an_inferred_set_stays_open`
  - `ticking: ∀ R. fn() -> Box[{ Tick, R }]`，`failing: ∀ E. fn() -> Failing[NotFound | E]`
  - `twice`（`both(ticking())`）：診断なし，`uses { Tick, Tock }`
  - `direct`（`only_tick(b: Box[{ Tick }])` に渡す）：`fn() -> Box[Tick]` と閉じる
  - `through`（無名関数を通して閉じた集合に流れる）：`fn() -> Box[Tick]` と閉じ，診断なし
- workspace 全体の結果は下の「workspace 全体」に書く

健全か

- 開いた v について，定義の体が v に課す制約は「下限 ⊆ v」と「v ⊆ 上限を持たない変数」だけ．前者はどの R を足しても成り立つ．後者の行き先の変数にも R が入るが，それらは上限を持たないので検査で落ちない．定義の外へは型引数 R として出るので，呼び出しごとに新しい集合変数で具体化される
- 閉じる条件を推移的に取ったので，R が閉じた集合（宣言された `uses`，`main` の空の R，閉じた関数型の引数）に届くことはない

仕様に書くこと（`[type.rules]` か型推論の節）

- 型注釈の無い定義の型で，名前付きの型の型引数や関数型の引数の位置にある集合は，体から分かる要素に加えて，残りを表す集合の型引数を持つ．ただし体の中でその集合が閉じた集合に含まれる場合は，体から分かる要素だけになる
- 表示への影響：型注釈の無い fn が集合を型引数に取る型（`Handler[E, R]` など）を返すと，`∀ E, R.` が増える

## 3. Calyx の部品から型注釈を外す

結論：外せた．`examples/calyx/main.emelx` の写し（scratchpad）で，`shelf`，`slow`，`inbox` を `fn slow() {` に，`notification` の戻り値の型 `-> Node[{ Clock, R }]` を消しても通る．`emela run main.emelx` の出力は元の例と 1 行も違わない（node に渡すパスの行を除く）

- 診断は元と同じ W4410 が 1 つ（`counter.emelx` の `outer`）だけ
- 追加で `demo` の `fn demo[R]() -> Node[{ Clock, R }]` も外して試した．通り，出力も同じ．`start` の `Calyx.run(demo())` も型検査を通る
- `notification` は引数の型（`ms: fn() -> Int fails {} uses { R }` など）に R が出るので `[R]` は残した．外せたのは戻り値の型だけ．top-level の fn の引数の型は省けないので，引数に関数を取る部品では集合の型引数を書く必要が残る
- 元の例のファイルは書き換えていない（セッション A と衝突するので）．取り込むなら 4 つの fn の注釈を外すだけでよい

壁 5 の残り

- 引数に関数を取る部品（`notification`）は `[R]` と引数の `uses { R }` を書く．NOTES の壁 5 で挙げた `Node[{ Clock, .. }]` のような名前の要らない集合の構文があれば省けるが，今回は試していない

## workspace 全体

- `cargo gc test --workspace --no-fail-fast`：3081 件が通り，1 件が落ちた．落ちたのは `runtime::task::test_clock_runs_on_virtual_time` で，「30 秒以内に終わる」という時間の assert（31 秒かかった）．並列のセッションのビルドと重なって遅くなっただけで，単独で流し直すと 3 秒で通った
- `emela-types` 以外の crate の snapshot（推論した型の表示を含むもの）は 1 つも変わらなかった
- 途中でディスクが一杯になり（`No space left on device`），本人の了承を得て他の worktree の `target/` を消してから流し直した

# Calyx を AntiWebUI の手前まで進める（TASK-3A）

2026-12-17．`TASK-3A.md` の 3 項目．順番は 3，1，2 に変えた（下の項 1 の「順番」）．

## 1. イベントを宛先の部品へ直接届ける（TASK-3A の 3）

結論

- host（`dom.mjs`）が slot ごとに mailbox を持つ．クリックは描いた部品の mailbox に直接入る．`Wrote(name)` だけは全 mailbox に配る（どの部品が読んだかは部品しか知らない）
- 根から木へ流す `relay`，`level`，`pump_shown`，`pump_hidden`，根の `Queue[Event]`，`pump_clicks` を消した
- イベントのコードは `slot * 1000 + index` をやめ，`listen(node, slot, id)` の 2 つの Int にした．id は部品の中の連番（`Drawn.next`）で，`<show>` の region と同じ数え方．衝突しない
- `emela run main.emelx` の出力は変える前と 1 文字も同じ（5 つの場面の出力を diff した）．`cargo gc test -p emela-driver markup` は通る

順番

- 項目 1（キー付きの一覧）は，描いた後で増える子の部品に event を届ける必要がある．放送の作りでは，子の Queue は鎖の各段の `with` の中にしか無く，後から段を足せない．capability はデータに入れて持てない（`[effect.escape]`）ので，部品の側で「slot から Queue への表」を作れない
- 表を host に持たせれば，Emela の側は slot（Int）と mailbox（`@external type`）だけを持てばよい．そこで項目 3 を先にやった

形

- `Alive` の init が `dom.open(slot)` で mailbox を作り，release が `dom.close(mail)` で閉じる．同じ slot で開き直したとき（`<show>` で外して出し直す），古い release が新しい mailbox を閉じないよう，close は「まだその slot の mailbox なら」だけ消す
- 子の部品は親の `Task.Group` の task `keep` で走る．`keep` は自分の group で部品を始め，`dom.until_stopped(slot)` で待つ．親は `<show>` で外すとき `dom.stop(slot)` を呼ぶ．`keep` が返ると group が部品を中断し，`Alive` の release が箱を空にする．出し直すときは `keep` をもう一度始める
- `stop` が先に来て `until_stopped` が後から待つ場合に備え，host は「止めろと言われた slot」を覚える．出す，外す，出すが続いても，止まるべき task が先に待つので取り違えない
- Event は `Clicked(id)` と `Wrote(name)` だけになった．利用者の型は外部関数の境界を越えられない（`[ext.boundary]`）ので，host は `{ kind, id, text }` の JS の値を持ち，`event_of` が Emela の `Event` に直す
- `play` の `Click(slot, id)` は，ページの `data-click="slot.id"` と同じ番号を取る

ブラウザ（terminal-browser．`emela build main.emelx` の後 `python3 -m http.server 8765` で配信）

- 全部の例が描かれ，`step+1` で counter のボタンが `+2` になり，`+2` を押すと count と badge が追う
- `start` の直後に `toggle` で隠し，1.5 秒後に出し直すと `slow: 0`（処理は中断され，状態は捨てられた）
- `open` で通知が出て，3 秒で `last: expired`
- slot は幅優先に振られる（demo 0，page 1，outer 2，shelf 3，inbox 4，counter a 5 …）．台本を書くときは HTML の `data-click` を見る

踏んだこと

- `run` の本体を `hosted(app, || { with never = Deferred[()] { never.await() } })` と書くと，ブラウザで即座に `interrupted` になった．閉じた closure の R は `{ S }` の具体化として推論され，Async が入らない．Async を使わない場所で作った Deferred の `await` は，その場で待つ同期の呼び出し（`$syncWait`，issue #942 の扱い）に compile され，完了させる者が居ないので中断される．仕様どおりの挙動で，コンパイラの誤りではない
  - 小さな例でも同じ（`around[S](body: fn() -> () uses { S }) uses { Async, S }` に `|| with d = Deferred[Int] { d.await() }` を渡すと `interrupted`）
  - `fn forever() -> () uses { Async }` と型に Async を書いた fn にして通した
  - 仕様の材料：「suspend の操作を呼ぶ closure が Async 無しに推論される」ことは書き手には見えない．`await` が同期になる場所に警告を出す価値がある

限界

- `Wrote` は全部の mailbox に入る．部品が多いと，読んでいない部品も 1 回ずつ起きて bindings を調べる．どの部品が何を読んだかを host に登録すれば宛先を絞れるが，読んだものは描き直すたびに変わるので今回はやらない
- mailbox と stop の表は JS のモジュールに 1 つずつ．1 つのページに Calyx の根を 2 つ置くと slot が衝突する．根ごとに host を分けるなら，slot を `Host` の中で振るのと同じく mailbox も根ごとに持つ

## 2. キー付きの一覧と，子の木の差し替え（TASK-3A の 1）

結論

- `<each items={...} key={|x| ...} render={|x| <.../>} />` を足した．並びが変わると，キーで行を対応させる．残った行は描いたもの（部品とその状態を含む）をそのまま持って動き，新しいキーの行を描き，消えたキーの行は部品を中断して外す
- 状態を読んだ子の thunk（`{if c { <a/> } else { <b/> }}`）は，読んだ状態が書かれると木を描き直す．中の部品は中断し，新しい木の部品を始める．テキストのままなら今までどおりテキストだけを直す
- todo の例（`main.emelx` の `todos`）を，Node.js の台本（場面 `todos`，テスト `calyx_components_hold_state_and_end`）とブラウザの両方で確かめた

形

- 描いたものに region の番号を振る．`<show>`，描き直す子，`each` の行がそれぞれ region で，中で描いた binding，ボタン，子の部品は外側の region の番号の列（`within`）を持つ．region を外すと，`within` にその番号を含むものをまとめて捨てる（`redraw` の最後の filter）
  - 入れ子は `within` が外側すべての番号を持つので，外の region を外せば中も消える
  - 子の部品は「捨てる前に動いていて，捨てた後に無い」ので `dom.stop(slot)` で止まる．増えた部品は「前に無く，後にある」ので `keep` で始まる．`<show>` の出し入れと同じ差分で済む
- Binding は `ChildAt`（テキストと木の両方），`ClassAt`，`ShowAt`，`EachAt` の 4 つ．`TextAt` は `ChildAt` に入れた
- 子が状態を読んだかは，最初に描くとき thunk を走らせて読んだ名前があるかで決める．読まなければ一度だけ描く（今までと同じ）
- 木を描き直す子は箱（`calyx-swap`）に描き，描き直すと新しい箱で `Dom.replace` する．`each` は箱（`calyx-each`）の中に行ごとの箱（`calyx-row`）を置き，描き直すと箱を空にして新しい順に行の箱を入れ直す（DOM の節点は使い回すので，部品の箱も残る）
- ボタンの番号は region と別の連番にした（`Drawn.buttons`）．同じ連番にすると，状態を読むテキストが番号を使い，前からある例のボタンの番号がずれた

`each` の型

```emela
pub fn each[A, R](
  items: fn() -> List[A] fails {} uses { R },
  key: fn() -> (fn(A) -> String fails {} uses { R }) fails {} uses { R },
  render: fn() -> (fn(A) -> Node[R] fails {} uses { R }) fails {} uses { R },
) -> Node[R]
```

- `Node[R]` は A を型引数に持てないので，`each` が `List[A]` を `Item(key, view)` の列に直してから `Each` に入れる．A は `each` の中で閉じる
- `key={|x| "#{x.id}"}` も `render={|x| ...}` も穴なので `|| |x| ...` に脱糖され，「関数を返す thunk」になる（最初の実験の問い 2 と同じ形）．`x` の型注釈は要らなかった．`items` から A が決まる
- キーは String．Int のキーは `"#{x.id}"` と書く．型引数 K にして `==` で比べると，比べられる型の制約を書く手段が要る

決めたこと

- `render` はキーが最初に現れたときに 1 回だけ，そのときの項目で走る．同じキーのまま項目の値が変わっても，行は描き直さない．値が変わる箇所は，行の中で状態を読む穴にする（あるいはキーに含める）．毎回 `render` を走らせて差分を取る作りは，部品の状態を保つ規則と合わせるのが難しく，今回はやらない
- 同じキーが 2 つあれば，最初のものだけを描く
- 描き直した中の `<spawn>` は始めない．work は部品と同時に始まるもの，という今までの意味を保つ
- 木を描き直す子は，読んだ状態が書かれるたびに描き直す．同じ枝のままでも描き直し，中の部品は始め直す（例の `mark title={"rest"}` は，一覧が書かれるたびに mount し直す）．枝が変わったときだけ描き直すには，枝を見分ける値が要る．`<switch on={...}>` のように枝の値を属性で取る要素にすれば，値が同じ間は木を保てる．次に足すならこれ
- ボタンの番号は描き直すたびに新しくなる（`clear` は `0.4`，`0.6`，`0.7` … と変わる）．台本は HTML の `data-click` を見て書く

確かめたこと

- Node.js の台本（`todos`）：足す（`mounted #3`），milk に印を付ける，並べ替える（`bread 3`，`eggs`，`milk (done)` の順で，印も部品の slot も付いて動く），eggs を消す（`unmounted #2`），clear（残りの行の部品が `unmounted`，空の枝の部品が `mounted #4`），足す（`mounted #5`，`unmounted #4`）
- 前からある 5 つの場面の出力は変わらない
- ブラウザ：同じ操作を `data-click` を押して `innerText` で読んだ．結果は台本と同じ

言語について見つけたこと

- `List.fold` の状態をタプル `(done, a)` で受けると，`done` の要素の型が分からず `r.key` が E3005 になった（`|r: Row|` と書いて通した）．畳み込みの初期値 `([], acc)` の `[]` の型が，畳み込みの本体を見るまで決まらないため．書けば通るので直していない

限界

- 状態の名前の単位で描き直すので，1 つの todo を書いても一覧全体の `each` と，一覧を読むすべての子が走る．`each` は残った行を描き直さないので DOM は動かないが，項目の列とキーは毎回作る
- region の番号を消すとき，binding とボタンと部品の列を `List.any` で毎回なめる．行の数が多いと遅い．AntiWebUI では region を木で持てば済む

## 3. 入力イベント（TASK-3A の 2）

結論

- `<input value={...} on_input={|text| ...} placeholder="..." />` を足した．値が変わるたびに host が `Input(id, value)` をその部品の mailbox に入れ，`on_input` を値で呼ぶ
- 例：todo の入力欄を部品 `adder`（状態は `Draft(text)`）にした．打った文字は `add bread` のようにボタンにも出る．`add` で `on_add` に文字を渡し，欄を空にする．Node.js の台本（`Type(1, 0, "bread")`）とブラウザの実際の打鍵の両方で確かめた

形

- `dom.mjs` の `listenInput(node, slot, id)` が DOM の `input` イベントを `{ kind: INPUT, id, text: node.value }` にして mailbox に入れる．イベントはコードだけでなく値も運ぶ．`Event` は `Input(Int, String)` を足した
- ボタンとテキスト欄は同じ連番（`Drawn.buttons`）で数え，`Listener(id, on, regions)` に `OnClick` か `OnInput` の属性ごと持つ．`serve` が `Clicked` と `Input` を種類で突き合わせる
- 要素の性質は `Class` と `Prop(name, thunk)` の 2 つにした（`value`，`placeholder`）．binding も `PropAt` 1 つで，状態を読めば書かれたとき設定し直す
- `value` は DOM の property に入れる．今の値と同じなら入れない．打った文字がそのまま状態に入って `value` が描き直されても，カーソルは動かない（`abc` の 1 文字目の後で `XY` を打つと `aXYbc`，カーソル 3）
- 台本の `Type(slot, id, text)` は欄の値を置き換えてから `Input` を入れる．HTML では `<input data-input="slot.id" value="...">` と出る

決めたこと

- `placeholder="what to do"` も thunk で受ける．最初の実験で「文字列リテラルの属性も `{}` と同じく thunk にする」と決めたので，`String` の引数にすると E3001 になった．`placeholder: String` と書けないのは素直でないが，脱糖の規則を 1 つに保つ方を取った（最初の実験の問い 1 の比較に，この例を足す）
- 入力欄は状態を持つ部品にするのを推す．todo の一覧と同じ状態に下書きを置くと，1 文字ごとに一覧を読む子（`each` と空の枝）がすべて走り，空の枝の部品は 1 文字ごとに mount し直す．`adder` に分けた例では，`tea` を打つ間 `rest` の部品（#5）は残っている
- `on_input` を経ずに `value` を状態にしない欄（打たせるだけの欄）も書ける．`value` の既定値は `|| ""` で，何も読まないので描き直さない

限界

- 値を運ぶイベントは `input` だけ．キー（Enter で足す），座標，focus と blur はまだ無い．同じ形（`listen_x` と `Event` の変種）で足せる
- 描き直す子の中に欄を置くと，描き直しで欄ごと作り直されるので focus と打ちかけの文字が消える．AntiWebUI では，描き直しても節点を使い回す（同じ形なら差分だけ当てる）仕組みが要る

## TASK-3A の確かめ

- `cargo gc test --workspace --no-fail-fast`：3081 件すべて通る（件数は前と同じ．calyx の確かめは既存のテスト `calyx_components_hold_state_and_end` に足した）
- 順番は 3，1，2 で，項目ごとにコミットした

# 取り込みと残りの確認（2026-12-17）

## セッション B（TASK-3B）を取り込んだ

- `experiment/emelx-3b` を fast-forward で取り込んだ（`892c61ce`〜`d32856d1`）．中身は上の「TASK-3B」の節
- 推論の変更（`body/errors.rs` の `solve_round` の後）を読んで確かめた．下限があっても上限に流れ込まない集合変数を閉じずに残し，その分を型引数にする．capability の集合は開かない
- `examples/calyx` の型注釈を外すのは，セッション A（同じファイルを触っている）を取り込んでからにする
- セッション B の作業中にディスクが一杯になり，B が本人の了承を得て 6 つの worktree の `target/` を消した．この worktree もビルドし直した

## 引数の既定値を IDE と `emela doc` に出す

`HANDOFF.md` の「まだ確かめていないこと」の 1 つ目．

確かめたこと（直す前）

- `emela doc` は `fn connect(host: String, port: Int) -> String` と出し，既定値が見えなかった．隠れた fn（`connect$port`）は出ていなかった
- シグネチャのヘルプも `connect(host: String, port: Int) -> String`
- 宣言の引数名 `port` の hover が `connect$port: fn() -> Int` を出した．隠れた fn の定義の位置を引数名に置いていたため

直したこと

- resolve が既定値を書かれたとおりの文字列で HIR の `Program::param_defaults` に残す．`emela doc` のシグネチャとシグネチャのヘルプが `port: Int = 5432` と出す（パイプで渡した最初の引数を除くときは番号をずらす）
- 隠れた fn は定義の位置を持たない（`span: None`）．source に隠れた fn の名前は無いので，hover や定義へ移動が引数名を隠れた fn と取り違えない．既定値の中の誤りは式の位置で報告されるので変わらない
- テスト `ide::ide_docs::default_values_in_signature_help_and_hover`
- 参照の上の hover（`connect` の呼び出しの上）は型だけを出す（`fn(String, Int) -> String`）．引数名も出さない作りなので，既定値も足していない

# 描画の効率化（仮想 DOM なし）

2026-12-17．仮想 DOM を持たずに，再描画を速く，メモリを少なくする．状態の書き込み 1 回あたりの仕事を，その状態を読んだ箇所だけに絞る．

## 測り方

- `emela run experiments/emelx/examples/calyx/main.emelx -- bench`（`Calyx.bench`，台本の `Report`）．`dom.mjs` が数える
  - `woken`：書き込みで起こした部品，`rerun`：走らせ直した binding，`made`：作った節点，`written`：節点への書き込み，`placed`：親に入れた節点，`replaced`：差し替えた節点，`ms`：このプロセスの CPU 時間
- 負荷：数字 1 つと，行ごとに状態を持つ部品を置いた `rows` 行の一覧（`board`，`cell`）．親の数字を 20 回書き，真ん中の 1 行の数字を 20 回書く
- 時間は CPU 時間（`process.cpuUsage`）にした．測っていた間，マシンの load average が 50 前後あり（他のセッションのビルド），壁時計の時間は 1 回ごとに倍ほど揺れた．CPU 時間は 3 回とも 1 割ほどの差に収まった
- 比べる相手は，直す前の版（`96cd2887`）に同じ数え上げだけを入れた写し

## 結果（500 行，CPU 時間，3 回の中ほどの値）

| 場面 | 直す前 | 直した後 |
|---|---|---|
| mount（3506 節点） | 188ms | 186ms |
| 親の数字を 20 回 | 680ms，`woken=10020` | 17ms，`woken=20` |
| 1 行の数字を 20 回 | 404ms，`woken=10020` | 4ms，`woken=20` |

- `rerun`，`written`，`made`，`replaced` は直す前と同じ（親は `rerun=40`，`written=20`）．速くなったのは，読んでいない部品を起こさなくなったことと，起きた部品の中の仕事が線形以下になったことによる
- 台本（`emela run main.emelx`）の出力は直す前と 1 文字も変わらない（107 行を diff で比べた）．テスト `runtime::markup` もすべて通る

## 直したこと

1. 購読：`Wrote(name)` を全部の部品に配っていた．部品は描いた binding が読んだ状態の名前を host に登録し（`Dom.subscribe`），host は書かれた名前を読んだ部品にだけ配る．部品の mailbox を閉じると登録も消える．同じ slot の mailbox を開き直すときは古い方の登録を消す（消さないと，待つ者のいない mailbox に event が溜まり続ける）
2. 一覧の照合（`draw_rows`）：古い行の検索，重複の確認，消えた行の検索がどれもリストを頭からなめていて，行数の 2 乗だった．キーの並びが前と同じなら何もせずに返す（`same_order`）．違うときはキーから行を `Map` で引き，DOM を並べ直すのはキーの並びが変わったときだけにした（前は毎回 500 行を外して付け直していた）
3. 列の作り方：binding，子の部品，work，listener の列を `List.append` で伸ばしていて 2 乗だった．描く間は先頭に足し，`mounted` と `redraw` で 1 回だけ反転する．`<each>` の binding は最初の描画でも再描画でも行の前に置く（前は最初の描画だけ後ろだった）
4. 子の部品の出入り：書き込みのたびに見えている子を前後で比べていた（子の数の 2 乗）．再描画で形が変わったとき（`<show>` の切り替え，木の差し替え，消えた region，増えた子）だけ比べ，比べるときも `Map` で引く（`Drawn.shaped`）

## 効いた順

- 1 回の書き込みの費用は「起こした部品の数 × 部品の中の binding と子の数」だった．購読で前者が全部品から 1 つになり，500 行では 1 行の書き込みが 100 倍速くなった
- 親の書き込みに残っていた費用の大半は，`<each>` が状態全体を読むので数字だけの書き込みでも一覧を照合し直すことと，その照合の `Map` 作りだった．`same_order` の近道で 150ms → 17ms

## まだ残っていること

- 名前の単位：状態のどの field を読んだかを区別しない．`<each items={b.get().cells}>` は数字だけの書き込みでも走り直す（今はキーをなめるだけで済む）．field の単位にするには，読んだ値を覚えて比べる（`items` が同じなら飛ばす）か，状態を細かく分けるかが要る．値を比べるには `Eq` が要る
- 値が同じでも書く：テキストや属性を走らせ直して同じ値になっても DOM に書く（`written`）．前の値を覚えて比べれば書かずに済む．覚える分だけメモリが増える
- mount の費用（3506 節点で 186ms）は変えていない．部品ごとの task，mailbox，Map の作り方を見直す余地がある
- メモリ：binding は読んだ名前の列を持ち，同じ名前を何度読んでも重複して持つ．部品ごとに `Drawn` を丸ごと作り直すので，書き込みのたびに binding の数だけの割り当てが起きる

## 子の部品を止める仕組みを軽くする（`keep` をなくす）

- メモリの内訳：同じ 500 行を，ただの markup の行と状態を持つ部品の行で描き比べた（`bench` の `plain rows`）．ヒープは 1 行あたり markup で約 4KB，部品で約 23KB．部品 1 つにつき約 19KB の上乗せがあった
- 上乗せの一部は，子の部品を外せるようにするための `keep` だった．部品ごとに専用の `Task.Group`，待つための task，host の Promise を持っていた（task を 1 つだけ中断する関数が無いので（`[task.interrupt]`），group ごと終わらせていた）
- 止め方を変えた．親が子の mailbox を開いて渡し（子の task が走り出す前に開くので，止める知らせが先に来ても失われない），止めるときは host がその mailbox に `Stopped` を入れる．子は `serve` から抜け，`acts` の group が終わるときに待っていた処理（`<spawn>`，クリックの処理）が中断され，`Alive` の release が後始末をする．外から見た振る舞いは同じ（台本の出力は直す前と同じ）
- `closable` は，自分から閉じたときと外から止められたときを分ける．止められたときは `on_close` を呼ばない（前も group ごと中断されていたので呼ばれなかった）

| 500 行（部品の行） | `keep` あり | `keep` なし |
|---|---|---|
| ヒープ | 16.3MB | 12.8MB |
| 1 行あたり | 約 23KB | 約 16KB |
| mount（CPU） | 141ms | 90ms |

- 残りの上乗せ（部品 1 つにつき約 12KB）は，部品の task の中断中の継続（`run_component` から `serve` の `next_event` までの関数の枠と handler の枠），`acts` の `Task.Group`，`Drawn` など．`acts` はクリックの処理が待つ（suspend する）かもしれないので要る

## 値が変わらなければ DOM に書かない

- binding が前回の値を持つ．テキストの子は表示中の文字列（`ChildAt` の `Option[String]`），属性は設定中の値（`PropAt`），`<show>` は表示中かどうか（前から持っていた）．走らせ直して同じ値なら DOM に書かない
- 負荷に `tens: #{count / 10}`（20 回の書き込みのうち 2 回しか値が変わらない）を足して確かめた．親の数字を 20 回書いたときの `written` は 40 → 22
- 持つ値は DOM にあるのと同じ文字列なので，JS では参照を共有するだけで，ヒープは変わらなかった（500 行で 12.8MB のまま）
- 台本の出力は直す前と同じ
