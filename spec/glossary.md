# Glossary `[glossary]`

The terms this specification uses, with the Japanese term used in discussions (proposals and issues may be written in Japanese). When a new term is needed, add it here first.

## Requirement keywords `[glossary.keywords]`

The key words "MUST", "MUST NOT", "REQUIRED", "SHALL", "SHALL NOT", "SHOULD", "SHOULD NOT", "RECOMMENDED", "NOT RECOMMENDED", "MAY", and "OPTIONAL" in this specification are to be interpreted as described in BCP 14 (RFC 2119, RFC 8174) when, and only when, they appear in all capitals.

| English | 日本語 | Use |
|---|---|---|
| MUST, MUST NOT | 〜しなければならない、〜してはならない | An explicit requirement. Statements that describe meaning are written in the present tense and are normative without a keyword |
| SHOULD, SHOULD NOT | 〜するのがよい | A recommendation |
| MAY | 〜してよい | A permission |
| is a compile error (E0xxx) | エラーになる | The program is rejected at compile time. Always written as "compile error" so that it is not confused with typed errors (`error`, `fail`) |
| is a defect | defect になる | Abnormal termination at run time ([error.defect]) |
| is an error (of a command) | （コマンドの）エラーになる | A command reports an error and stops, for a problem that is not in the program being compiled (an invalid `Pome.lock`, an unreachable proxy). A diagnostic code is given only when the table in [diag.list] lists one |
| implementation-defined | 実装依存 | The implementation chooses and need not document the choice unless stated |
| unspecified | 規定しない | Programs must not depend on it |
| normative, informative | 規範、参考 | An informative section starts with "Informative." |

## Terms that depend on context `[glossary.context]`

| English | 日本語 | Meaning |
|---|---|---|
| suspend, suspension | 中断（suspend fn） | A call that may stop its caller until it has its result ([dyn.suspend]) |
| interrupt, interruption | 中断（グループの終わり、兄弟の失敗） | Stopping a task from outside and unwinding it ([task.interrupt]) |
| suspension point | 中断点 | Where interruptions take effect ([task.basic]) |
| close, closing (code) | 閉じる | Interrupting what is no longer continued ([task.interrupt]) |
| exhaustion, local exhaustion, global exhaustion, exhausted (a with) | 枯渇、局所の枯渇、全体の枯渇、枯渇した | Nothing can run and nothing can wake what waits ([dyn.suspend]) |
| start, cancel, done (an operation of the host) | 始める、取り消す、終わった | The exchanges of an external `suspend fn` ([ext.call]) |
| type parameter | 型引数（宣言） | The `A` in `fn f[A]` |
| type argument | 型引数（使う所） | The `Int` in `List[Int]` |
| generator, step (a generator), close (a generator) | ジェネレータ、進める、閉じる | A computation that stops at a call of `yield`, continuing it with `next`, and interrupting it where it stopped ([api.std.generator]) |
| line continuation | 行の継続 | [lex.continuation] |
| requirement, requires(H) | 依存、依存(H) | Effects a handler needs |
| captured capabilities, captures(H) | 取り込んだ capability、取り込み(H) | Capabilities in the types of the arguments of an item of a with ([type.rules]) |
| dependency | 依存（Pome） | A Pome that another Pome uses |
| free | 解放（メモリ） | Returning memory |
| release | release | The cleanup block of a handler |
| version | 版 | A version of a Pome or of the compiler |
| the 0.20 series | 0.20 系 | |
| std layer | 層 | The value, effect, platform and test layers of std ([lib.layers]). A `layer` declaration is always written in code font |
| level | 層（1.2 の日常の層、基盤の層） | The everyday level and the foundation level of the language ([intro.layers]) |
| unwind | 巻き戻す（継続） | Running releases while a computation is abandoned |
| semaphore, permit | セマフォ、許可 | A Semaphore and what a task takes from it to run ([task.semaphore]) |
| queue, capacity, close (a queue) | キュー、容量、閉じる | A Queue, how many values it holds, and saying no more values will come ([task.queue]) |
| wrap around | 巻き戻る（整数のあふれ） | Two's complement overflow ([target.number]) |
| requirement | 依存（ハンドラ） | See requires(H) above |
| version requirement | 要求（Pome の version） | The minimum version a `Pome.toml` asks for ([module.pome]) |

## Terms `[glossary.terms]`

| English | 日本語 |
|---|---|
| capability, capability value (a handler after its init has run and until its release has ended; each item of a with that opens a handler makes one) | capability |
| identity (what types and R tell apart among capabilities: the item that opens a capability makes one, and each item `x = E` that binds it makes another, which ends with that with) | identity |
| capability type (the type `use E` of a capability), capability parameter (a parameter of type `use E`) | capability type、capability parameter |
| capability-bound type (a type declared with `uses E`, whose values live only while a capability of E does) | capability-bound type |
| borrowed callback (a callback passed to a `@borrowed` parameter of an external function) | borrowed callback |
| named item (`with x = Item`) | 名前付きの項目 |
| provide by name (a with removing the name of an effect from R) | 名前で供給する |
| widen (treating a capability in R as the name of its effect) | 広げる |
| operation | 操作 |
| provide, provides(H) | 供給する、供給(H) |
| leak (a value whose type or effect set contains a capability, or an identity, leaves the with that made it) | 持ち出す |
| provider (the handler that provides an effect or a label by name) | 担い手 |
| source (the `S` of an item `X by S`) | 中身 |
| underlying effect (of a label) | 元のエフェクト |
| system handler (`System*`) | 本物のハンドラ |
| test handler (`Test*`) | テスト用のハンドラ |
| effect set | 効果の集合 |
| host effect (an effect whose only handler is the host: `Async`, `Io`) | host effect |
| host kind (a requirement that the host of a launch is of a kind: `ProcessHost`, `PageHost`). Not a kind (種) of a type parameter, and not a host type (`[ext.host-type]`): a host type is the type of a value of the host, and a host kind is an element of R | host の種類 |
| error set | エラーの集合 |
| divert (postfix `!`), rejoin (postfix `?`) | 流出、還流 |
| set type parameter | 集合の型引数 |
| hidden set variable | 見えない集合変数 |
| opaque set | 中身の分からない集合 |
| kind | 種 |
| unification, generalization, inference | 単一化、汎化、推論 |
| type annotation | 注釈（型） |
| attribute | 注釈（`@test` など） |
| constructor, variant | 構成子、バリアント |
| record update | 部分更新 |
| binding | 束縛 |
| arm, guard | 腕、ガード |
| exhaustive, redundant, refutable | 網羅、冗長、反駁可能 |
| tail call, tail position | 末尾呼び出し、末尾位置 |
| supertrait | 上位の Trait |
| default implementation | 既定の実装 |
| deriving | 導出 |
| bound (`[A: Ord]`), constraint | 制約 |
| anonymous function | 無名関数 |
| loop expression, initial value (of a parameter of a loop expression) | loop 式、最初の値 |
| function value | 関数の値 |
| unwind, unwinding | 巻き戻す、巻き戻り |
| atomically (without interleaving) | 一息に |
| launch | 起動 |
| sibling | 兄弟 |
| completion, cancellation | 完了、取り消し |
| queue | 待ち行列 |
| bundled core, bundled std | 同梱の core、同梱の std |
| external function | 外部関数 |
| pure fn (an external function declared with `pure`, `[ext.decl]`). Not the same as a pure function, whose E and R are empty (`[type.judgment]`): the compiler checks that, and trusts a pure fn. Nor the same as the constraint Pure on effect sets (`[type.effect-bound]`) | pure fn |
| host | ホスト |
| boundary type | 境界を越えられる型 |
| entry adapter | 入口アダプタ |
| single-file mode | 単独ファイル |
| source root, test root | ソースのルート、テストのルート |
| root name | ルート名 |
| dependency graph | 依存の木 |
| entry module, entry point | エントリ |
| output directory | 出力先 |
| build target | ビルド対象 |
| diagnostic, note, help, primary location | 診断、注記、助言、主位置 |
| reserved name, reserved word, contextual keyword | 予約名、予約語、文脈依存の語 |
| qualified | 修飾 |
| lexical | 字句 |
| terminator | 区切り |
| grapheme cluster, code point | 書記素クラスタ、コードポイント |
| static data | 静的なデータ |
| reference counting | 参照カウント |
| product type, sum type | 直積、直和 |
| set variable, opaque set variable | 集合変数、中身の分からない集合変数 |
| tag (of an error) | タグ |
| parameter, argument, argument name | 仮引数、引数、引数名 |
| positional argument, named argument | 位置引数、名前付き引数 |
| matching, scrutinee | 照合、match の対象 |
| postfix, prefix | 後置、前置 |
| precedence, associativity, short-circuit evaluation | 優先順位、結合、短絡評価 |
| unary minus | 単項マイナス |
| interpolation | 補間 |
| rebinding | 束縛し直し |
| instantiate, monomorphize | 具体化、単相化 |
| recover | 復帰 |
| combinator | 組み合わせ関数 |
| total order, lexicographic order | 全順序、辞書式順序 |
| suspending call, suspending function, non-suspending context | 中断しうる呼び出し、中断しうる関数、中断しない文脈 |
| suspending copy | 中断用の写し |
| operation implementation | 操作の実装 |
| on the spot (answer, complete) | その場で |
| the launch stalls | 起動が止まる |
| virtual time | 仮の時刻 |
| evidence table | 証拠の表 |
| plug in (with `by`), merge (`L by E`), serve (in an item `X by S`, the handler that S denotes serves X) | 差し込む、合流、担う |
| expected type, actual type, common type | 期待する型、実際の型、共通の型 |
| lower bound, upper bound | 下界、上界 |
| principal type | 主要型 |
| row polymorphism, polymorphic recursion, monomorphic | 行多相、多相再帰、単相 |
| syntax error, lexical error | 構文のエラー、字句のエラー |
| lexing, parsing, token, terminal symbol, longest match | 字句解析、構文解析、字句、終端記号、最長一致 |
| band (of diagnostic codes), stage, message | 帯、段、文面 |
| retire (a diagnostic code) | 欠番にする |
| conformance test | 適合テスト |
| edit distance | 編集距離 |
| source text (of an expression) | 字面 |
| trailing comment, indentation, align, head, header | 行末のコメント、字下げ、揃える、頭、見出し |
| ingest, transparency log, identity, version selection, version bump | 取り込む、透明性ログ、識別、version の選び方、版の上げ方 |
| self-import, re-export, public API | 自己 import、再公開、公開 API |
| launcher module, early exit | 起動用のモジュール、途中の終了 |
| exit code, external linkage | 終了コード、外部結合 |
| completion candidate, modifier | 補完の候補、修飾子 |
| doc comment, encoding, replacement character | ドキュメントコメント、符号化、置換文字 |
| overflow, saturate | あふれ、飽和 |
| balanced tree, weight-balanced tree | 平衡木、重み平衡木 |
| request, response | 要求、応答（Http） |
| percent-encoding | パーセントエンコーディング |
| bundle (a layer of handlers), replacement | 束、差し替え |
| assertion helpers | テストの検証の部品 |
| constructed form | 構築の形 |
| segment (of a path) | 要素 |
| proleptic Gregorian calendar, leap second | 先発グレゴリオ暦、閏秒 |
| cryptographically secure random source, pseudo-random number | 暗号論的に安全な乱数源、擬似乱数 |
| design flaw | 設計の不具合 |
| last resort | 逃げ道 |

Used as they are: defect, escape, fail, fails, use, uses, with, handler, layer, effect, Immediate, Pure, Async, Io, task, fiber, Tasks, Queue, Prelude, Pome, trait, Tier.
