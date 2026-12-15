---
title: Browser apps on the JS target
authors: [Alliana]
status: draft
pr:
issue:
decided:
touches: [target, target.js.host, target.js.module, lib.layers, lib.browser-app (new), api.std.html (new), api.std.browser (new), cmd.build, diag.list]
requires: []
related: []
---

# Browser apps on the JS target

## Summary

browser の page を JS target の host に加える．browser で動く program は `@entry(Browser.app)` の fn で始まり，`main` と同じように `with` で handler を選んでから `Browser.run(model, view)` を呼ぶ．model は `State[M]` に置き，`view` は model から `Html` を返す．event handler は `State[M]` と，呼び出し側の with が用意する effect を使う普通の fn で，fiber として動く．待つ処理も途中の状態の更新も，handler の中にそのまま書ける．メッセージの型も update 関数も要らない．host の違いは `PageHost`（`[effect.host]`）で表し，target は増やさない．

## Motivation

- `[target]` は「Browsers are not a target」と決めている．Emela で frontend を書く手段がない
- JS の出力は ES modules なので，bundler に渡せば browser で読み込める．host effect が入ったので，process 専用の handler を page で使うことは型で止められる．残っているのは次の 2 つ
  - page の program の起動と終わり方．page の program は host（page の JS）が任意の時点で起動し，任意の時点で止めたい
  - 画面と状態を書く方法．書き手が `@external` で DOM を直接叩くと，アプリを書く人が foundation level を知る必要がある（`[intro.layers]` が設計の欠陥として扱う形）
- 状態と非同期は，Emela ではすでに `State`（`[effect.state]`）と fiber（`[fiber]`）で書ける．UI のためにメッセージの型と update 関数を導入する必要はない．状態の遷移を純粋な関数に集め，副作用を値（コマンド）として返すのは，effect を持たない言語での回避策で，Emela は effect でそのまま書ける

## Proposal

### 書き手が書くコード

```emel
import Std.Browser
import Std.Html.{button, div, on_click, text}
import Std.Platform.{Platform}
import Std.State.{State}

type Model(count: Int, name: String) derive Eq

@entry(Browser.app)
pub fn app() {
  with Platform, LiveApi {
    Browser.run(Model(count: 0, name: "-"), view)
  }
}

fn view(model: Model) {
  div(
    [],
    [
      button([on_click(increment)], [text("+")]),
      button([on_click(load)], [text("load")]),
      text("#{model.count} #{model.name}"),
    ],
  )
}

fn increment() -> () uses { State[Model] } {
  (use State[Model]).update(|m| Model(count: m.count + 1, ..m))
}

fn load() -> () uses { State[Model], Api } {
  (use State[Model]).update(|m| Model(name: "loading", ..m))
  name = (use Api).name()
  (use State[Model]).update(|m| Model(name:, ..m))
}

@test
fn increment_adds_one() {
  (_, m) = State.run(Model(count: 0, name: "-"), || increment())
  assert m.count == 1
}
```

JS 側（bundler が読み込む page の module）：

```js
import { mount } from "./target/emela/js/main.mjs";

const unmount = new AbortController();
await mount(document.getElementById("app"), unmount.signal);
```

- `app` は `main` と同じ形をしている．`with` で handler を選び，その中で app を動かす．`with Process` を書くと `ProcessHost` が残り，`Browser.app` に渡せない
- `view` の型は推論される（注釈は要らない）
- handler は待ってよい．`load` は `loading` を書いてから `Api` を待ち，その間に来た `+` も処理される
- テストは `State.run` で初期 model を与え，handler を呼ぶだけ．`Api` は test handler に差し替える

### Meaning

- `Browser.app` は `PageHost` と `Page` を提供する entry adapter（`[ext.entry]`）．`Page` は描画先の要素と event を扱う std の effect で，generic ではない．出力の `main.mjs` は `mount(root, signal)` を export する
- `mount` の 1 回の呼び出しが 1 つの launch．launch は `signal` が abort されるまで終わらない．abort されると launch は interrupt され，動いている handler の fiber も止まり，待っている external function の `AbortSignal` も abort される（`[target.js.abort]`）．`mount` が返す Promise はその後に resolve する
- `Browser.run(init, view)` は次のことをする
  - `State.run(init, ...)` で model を `State[M]` に置く
  - その中に scope（`[fiber.scope]`）を作り，event が来るたびに，最後に描画した `Html` でその event に結び付いた handler を fork する．handler は `Browser.run` を呼んだ場所の with の handler を使う
  - model が変わったら `view(model)` を描画し，`root` の下の DOM をそれに合わせる
- handler どうしは fiber として並行に動く．`State.update` は不可分なので（`[effect.state]`），途中の状態は他の fiber から見えない
- `Html[M, R]` は値で，std の value layer に置く．要素，属性，テキスト，event handler からなる木．event handler は `fn() -> () uses { State[M], R }`（入力値を受け取るものは `fn(String) -> () uses { State[M], R }`）．handler を含むので `==` は定義されない

### Typing rules

- `Browser.app` の第 1 引数は `fn() -> () fails {} uses { Page, Async, PageHost }`
- `Browser.run[M: Eq, R](init: M, view: fn(M) -> Html[M, R]) -> () uses { Page, Async, R }`．`R` は handler が使う effect で，呼び出し側の with が用意する．`M: Eq` は「model が変わったか」を決めるため

## Prototype

2026-11-19，emela 0.28.0 で確かめた．std は変えていない．scratchpad の program で `Html` と `Browser.run` を自前で書き，event は click する label の列で模した．

- event handler を `State[M]` を使う fn にした形（Node）：`State.run` の中の `Fiber.scope` で handler を fork し，1 ms ごとに model を前の描画と `!=` で比べて描き直した．`["+", "load", "+"]` を流すと次の順に描画された．`load` が待つ間の `loading` と，待ちの間に来た `+` の両方が反映された

  ```
  render: [+] [load] 0 -
  render: [+] [load] 1 -
  render: [+] [load] 1 loading
  render: [+] [load] 2 loading
  render: [+] [load] 2 alice
  ```

- handler が使う effect を `Html[M, R]` の `R` にし，`Browser.run[M: Eq, R]` を呼び出し側の `with Platform, FakeApi` の中で呼んだ．`load` は書き手の effect `Api` を使えた．`view` は型注釈なしで推論された．`@test` で `State.run(init, || increment())` が通った
- `PageHost` の entry adapter（別の program）：`@export(js, "mount")` の adapter が `uses { PageHost }` の DOM external を使い，`emela build` は `mount` を export する `main.mjs` を出した．偽の DOM 要素を Node から渡すと，click で表示が更新され，`AbortController.abort()` で `mount` の Promise が resolve した．unmount は `Fiber.race` で「abort を待つ fiber」と「app」を競わせて書いた
- runtime は `beforeExit` を「host にあれば」使う形になっている（`emela_runtime.mjs` の `$export`）．browser にないことは障害にならない
- `@entry` の fn が `with Process` を書くと E0440「`start` does not fit `app`」になり，原因の host effect が示されない（Diagnostics を参照）

prototype で分かった言語の制約が，この形を選ばせた．

- generic な handler は書けない（`[effect.decl]`）．std が任意の model 型やメッセージ型について effect の handler を用意することはできない
- 書き手の effect の operation は，effect を持つ closure を受け取れない（`[effect.decl]`，E0424）
- 任意の型について提供できるのは intrinsic の `State.run` と `Fiber.scope` だけ．この案は model を `State.run` に，handler の実行を `Fiber.scope` に任せることで，どちらの制約にも当たらない．`Page` は generic でないので，普通の handler で書ける

## Specification changes

### `[target]`

Replace:

> The JS target assumes a host that runs on a server: Node 22 or later, or Bun 1.4.3 or later. Browsers are not a target. The platform handlers (15.2) do not specify how they behave in a browser.

with:

> The JS target runs in two kinds of hosts (`[effect.host]`). A program whose entry provides ProcessHost (main, a test, `Http.serve`) runs in a process: Node 22 or later, or Bun 1.4.3 or later. A program whose entry is `Browser.app` (`[lib.browser-app]`) runs in a page of a web browser.

### `[target.js.host]`

Add:

> - In a page, the host gives no notification that the event loop has become empty. A launch of `Browser.app` ends only when its `AbortSignal` is aborted (`[lib.browser-app]`), and a launch that is waiting is not interrupted.

### `[target.js.module]`

Add a row:

> | `main.mjs` (page) | When the entry is `Browser.app`, the named export `mount(root, signal)`. No `serve.mjs` is written |

### `[lib.layers]`

Add `Html` to the value layer and `Browser` to the platform layer.

### `[lib.browser-app]` (new)

> ## 15.x Browser apps `[lib.browser-app]`
>
> - A program whose entry module has an fn with `@entry(Browser.app)` is a browser app. The fn has no parameters and returns `()`. It is given Async, PageHost and Page.
> - On JS, `Browser.app` is the named export `mount(root, signal)` of `main.mjs`: `root` is a DOM element, and `signal` is an `AbortSignal`. Each call is one launch. The launch ends when `signal` is aborted: the launch is interrupted (`[fiber.interrupt]`), and the waits on external functions are aborted (`[target.js.abort]`). The Promise that `mount` returns then resolves to `undefined`. If the fn returns before that, the launch ends and the Promise resolves.
> - `Browser.run(init, view)` keeps the model in a `State[M]` whose initial value is `init` (`[effect.state]`), and does not return until the launch ends.
>   - It renders `view(model)` and makes the DOM under the element of Page match it. When the model changes (by `!=`), the DOM is made to match `view` of the new model before the host renders the next frame.
>   - For each event of the DOM that the rendered `Html` binds to a handler, it forks the handler into a scope under `Browser.run` (`[fiber.scope]`). The handler uses the handlers in effect where `Browser.run` was called. Handlers run concurrently.
> - A defect in a handler ends the launch with the defect, and the Promise of `mount` rejects (`[target.js.outcome]`). An error cannot reach `Browser.run`, because a handler has an empty `fails`.

### `[api.std.html]` (new), `[api.std.browser]` (new)

API tables to be written after the open questions on the API are decided. `Std.Browser` declares at least the effect `Page`, the entry adapter `app` and `run`. `Std.Html` declares `Html[M, R]`, the functions that make elements, attributes, text and event attributes (`on_click`, `on_input`), and `to_string`.

### `[cmd.build]`

Add:

> - When the entry is `Browser.app`, `emela build` writes `main.mjs` with the export `mount` and the files of `[target.js.module]`. `emela run` reports that a browser app cannot be run as a process and exits with code 2.

### `[diag.list]`

- E0440: when the mismatch is a host effect (the fn needs ProcessHost and the adapter provides PageHost), add a note that names it: ``= note: `app` needs `ProcessHost`, and `Browser.app` provides `PageHost` ``.
- A new code for `@entry(Browser.app)` on the wasm and native targets: ``browser apps are not supported on the `wasm` target yet``.

## Diagnostics

- [ ] E0440 に host effect の note を足す（prototype で見つけた）
- [ ] wasm と native で `Browser.app` を build したときの code（番号未定）

## Compatibility

- 足すだけで，今 compile が通る program は変わらない
- `[target]` の「Browsers are not a target」を消す

## Implementation

- `emela-core`：`std/html.emel`，`std/browser.emel` と DOM を扱う `std/browser.mjs`．adapter，描画，event の受け渡しは Emela と `@external` で書ける（prototype で確認）．model の変化は `!=` で見る
- `emela-cli`：`emela run` で browser app を拒む
- `emela-types`：E0440 の note
- Vite などの bundler との統合は spec の外で，wasm の compiler（`emela-playground`）を使って別に作る

## Alternatives

- メッセージの型と純粋な update 関数（model，update，view の分離）にし，待つ処理を task（closure）の値で返す：prototype で動いたが，`Msg` の enum，update の `match`，task の型が増える．非同期の処理が「task を返す → 結果の `Msg` を受ける」の往復に分かれ，途中の状態（`loading`）を書くにも `Msg` が要る．`State` と fiber で直接書ける言語では回り道になる
- update 関数が `Tasks[Msg]` の effect で task を fork する：generic な handler は書けず，書き手の effect の operation は effect を持つ closure を受け取れないので，std で用意できない
- event handler が使える effect を固定の集合（`Platform` の 4 つ）にする：書き手の effect（`Api` など）が使えない．`R` を `Html` に持たせ，呼び出し側の with に任せる方が `main` と同じ形になる
- browser を別 target にする：target が増え，出力と runtime がほぼ同じものを 2 つ持つ
- `mount` が `unmount` 関数を返す：`@export` の fn は launch の終わりで resolve する Promise を返す（`[target.js.module]`）．止める合図は `AbortSignal` で受け取る方が，既存の規則に新しい形を足さずに済む
- 細粒度の reactive な値（signals）で DOM を更新する：値が immutable な言語では，値の同一性に頼る仕組みより木を比べる方が規則が少ない

## Prior art

- 仮想 DOM の差分適用
- 状態を effect に置き，UI の event handler を effect を使う普通の関数として書く設計（algebraic effects による状態と非同期の扱い）
- model と view を分け，view を model の関数にする設計（The Elm Architecture の view の部分）

## Open questions

- 外からの継続的な入力（タイマー，WebSocket，URL の変化）の受け方．`Browser.run` に「最初に fork する fn」を渡す引数を足すか（`tick` を `Clock.sleep` と `State.update` の再帰で書く），書き手が `Browser.run` の外で fiber を作るか
- 同じ handler が並行に走ることの扱い．`load` を 2 回押すと 2 つの fiber が走る．それでよいか，前の fiber を止める手段（`Html` の属性など）を用意するか
- `M: Eq` を求めるか．runtime が値の同一性で変化を見れば `Eq` は要らないが，その判定は Emela では書けず，std の中に intrinsic が要る
- `Html[M, R]` の API の範囲（要素と属性をどこまで std に持つか，custom element への escape hatch）．`view` をテストするための関数（label で button を探し，その handler を取り出すなど）を std に持つか
- 部品ごとの状態．今の案は model 全体が 1 つの `State[M]`．部品に model の一部だけを渡す方法（capability 型 `use State[Sub]` やラベル）を用意するか
- DOM を合わせる規則をどこまで spec に書くか．要素の再利用（input の focus が保たれるか）を決めるか
- page での `SystemHttp` の扱い．browser の fetch では送れない header（`cookie`，`host` など）と CORS がある．process と同じ結果にならない request を失敗として定めるか
- 動作を確かめる browser の範囲と version
- `emela run` で開発用の server を立てて page を開くか（今の案は exit code 2 で拒む）
- server で `view` を文字列にして page で引き継ぐか（hydration）．引き継ぐなら別の proposal

## Decision
