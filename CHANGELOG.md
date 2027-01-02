# Changelog

All notable changes to the Emela compiler are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project aims to
follow [Semantic Versioning](https://semver.org/) (in the `0.y.z` range, a minor
bump may include breaking language changes while the language stabilizes).

## [Unreleased]

## [0.30.1](https://github.com/emela-lang/emela/compare/v0.30.0...v0.30.1) - 2027-01-02

### Other

- update Cargo.lock dependencies

## [0.30.0](https://github.com/emela-lang/emela/compare/v0.29.3...v0.30.0) - 2026-12-31

Code name: **Alice**

### Added

- [**breaking**] dyn-handler と scoped-with を stable にし，handler の旧形式に警告を出す ([#1789](https://github.com/emela-lang/emela/pull/1789)) (by @Allianaab2m)
- [**breaking**] 関数を境界型から外し，host と関数を受け渡さないようにする ([#1736](https://github.com/emela-lang/emela/pull/1736)) (by @Allianaab2m)
- [**breaking**] 式として書いた use E をコンパイルエラー E4410 にする ([#1677](https://github.com/emela-lang/emela/pull/1677)) (by @Allianaab2m)
- [**breaking**] 環境変数 EMELA_NODE を読むのをやめ，W9101 をなくす ([#1672](https://github.com/emela-lang/emela/pull/1672)) (by @Allianaab2m)
- .emelx ファイルで，呼び出しの木をマークアップとして書けるようにする ([#1560](https://github.com/emela-lang/emela/pull/1560)) (by @bea4dev)
- Std.Command で外のプログラムを起動して終わりを待てるようにする ([#1530](https://github.com/emela-lang/emela/pull/1530)) (by @Allianaab2m)
- EMELA_LIB_DIR で，同梱の core と std をディレクトリから読む ([#1523](https://github.com/emela-lang/emela/pull/1523)) (by @Allianaab2m)
- *(cli)* 推論できる注釈と古い書き方を `emela lint --fix` で直せるようにする ([#1520](https://github.com/emela-lang/emela/pull/1520)) (by @Allianaab2m)
- State を with と layer の項目，by の右に書けるようにする ([#1321](https://github.com/emela-lang/emela/pull/1321)) (by @Allianaab2m)
- [**breaking**] generator，枯渇，Tasks と Queue を入れ，スケジューラを Emela で書く ([#1288](https://github.com/emela-lang/emela/pull/1288)) (by @Allianaab2m)
- [**breaking**] ホストに触れる計算を Io で表し，純粋な外部関数を pure fn と書けるようにする ([#1281](https://github.com/emela-lang/emela/pull/1281)) (by @Allianaab2m)
- *(cli)* main をビルドした emela に次のバージョンを名乗らせる ([#1268](https://github.com/emela-lang/emela/pull/1268)) (by @Allianaab2m)
- ビルドツールのために，コンパイラの各段階の結果を JSON で返す emela compiler を足す ([#1267](https://github.com/emela-lang/emela/pull/1267)) (by @Allianaab2m)
- [**breaking**] option-error-operators を stable にし，隣り合う `?` を E1118 にする ([#1793](https://github.com/emela-lang/emela/pull/1793)) (by @Allianaab2m)
- トップレベルの fn の引数に既定値を書けるようにする ([#1770](https://github.com/emela-lang/emela/pull/1770)) (by @Allianaab2m)
- [**breaking**] ホスト型に uses を書くと E5007 にし，Task を境界型から外す ([#1765](https://github.com/emela-lang/emela/pull/1765)) (by @Allianaab2m)
- 実験的機能 scoped-with で scoped with を書けるようにする ([#1699](https://github.com/emela-lang/emela/pull/1699)) (by @Allianaab2m)
- 実験的機能 dyn-handler で dyn handler と provide を書けるようにする ([#1638](https://github.com/emela-lang/emela/pull/1638)) (by @Allianaab2m)
- [**breaking**] finally，continue，null，nil，typeof，ensure，instead を予約語にし，W1001 をなくす ([#1663](https://github.com/emela-lang/emela/pull/1663)) (by @Allianaab2m)
- [**breaking**] handler の値を handler の名前で作る書き方と，名前で照合するパターンをエラーにする ([#1648](https://github.com/emela-lang/emela/pull/1648)) (by @Allianaab2m)
- [**breaking**] arm の guard を if の後ろに書いたら E1406 のエラーにする ([#1654](https://github.com/emela-lang/emela/pull/1654)) (by @Allianaab2m)
- [**breaking**] with の項目 `X by S` で，効果とラベルを S から満たせるようにする ([#1597](https://github.com/emela-lang/emela/pull/1597)) (by @Allianaab2m)
- impl と handler の fn を `fn name by e` で委譲できるようにする ([#1521](https://github.com/emela-lang/emela/pull/1521)) (by @Allianaab2m)
- 実験的機能 ensure で ensure 文を書けるようにする ([#1245](https://github.com/emela-lang/emela/pull/1245)) (by @somnicattus)
- エフェクトの別名を，呼び出しの引数に書けるようにする ([#1592](https://github.com/emela-lang/emela/pull/1592)) (by @Allianaab2m)
- `.emelx` のマークアップを，fmt と言語サーバーと Vim で扱う ([#1562](https://github.com/emela-lang/emela/pull/1562)) (by @bea4dev)
- 末尾呼び出しに見える自己呼び出しを emela lint が報告するようにする ([#1556](https://github.com/emela-lang/emela/pull/1556)) (by @Allianaab2m)
- 名前付きの項目 x = E で，E を提供している capability を束ねる ([#1519](https://github.com/emela-lang/emela/pull/1519)) (by @Allianaab2m)
- `escape` の腕での自分自身の呼び出しをスタックを使わないループにする ([#1516](https://github.com/emela-lang/emela/pull/1516)) (by @Allianaab2m)
- *(types)* [**breaking**] with と layer の項目の括弧を省くのを E4108 にする ([#1270](https://github.com/emela-lang/emela/pull/1270)) (by @Allianaab2m)
- [**breaking**] 同梱のソースだけが import できる Rootstock を予約し，internal 属性をなくす ([#1218](https://github.com/emela-lang/emela/pull/1218)) (by @Allianaab2m)
- [**breaking**] 符号なし整数型 UInt8，UInt，UInt64 を stable にする ([#1148](https://github.com/emela-lang/emela/pull/1148)) (by @Allianaab2m)
- [**breaking**] capability を持つフィールドのある error をコンパイルエラー E4411 にする ([#1754](https://github.com/emela-lang/emela/pull/1754)) (by @Allianaab2m)
- [**breaking**] handler に渡した capability を，それを開く with の R に入れる ([#1280](https://github.com/emela-lang/emela/pull/1280)) (by @Allianaab2m)
- *(std)* Std.Seq の引数名と純粋さを仕様に合わせ，Http.serve のタスクで ProcessHost を使えるようにする ([#1752](https://github.com/emela-lang/emela/pull/1752)) (by @Allianaab2m)
- *(core)* Int.MIN / Int.MAX と Int64.MIN / Int64.MAX を追加する ([#683](https://github.com/emela-lang/emela/pull/683)) ([#1690](https://github.com/emela-lang/emela/pull/1690)) (by @isoshigi)
- Map と Set で any と all を呼べる ([#1384](https://github.com/emela-lang/emela/pull/1384)) (by @Nyanziba)
- *(native)* 自分のイベントループを持つホストが，ランタイムのスレッドでそれを回せるようにする ([#1782](https://github.com/emela-lang/emela/pull/1782)) (by @bea4dev)
- *(lsp)* `{` を打った時点で import，effect の集合，文字列補間の候補を出す ([#1788](https://github.com/emela-lang/emela/pull/1788)) (by @Allianaab2m)

### Fixed

- *(driver)* test --target wasm の起動失敗で Wasmtime の案内を出す ([#1659](https://github.com/emela-lang/emela/pull/1659)) ([#1686](https://github.com/emela-lang/emela/pull/1686)) (by @isoshigi)
- *(c)* 標準入力を閉じて始めたプログラムが，読むところで待ち続けるのを直す ([#1441](https://github.com/emela-lang/emela/pull/1441)) (by @Nyanziba)
- *(pome)* Pome.toml の書き間違いを，その表を読むコマンドにだけ知らせる ([#1588](https://github.com/emela-lang/emela/pull/1588)) (by @Nyanziba)
- ホストが後から呼んだコールバックの defect で，release が走らないのを直す ([#1330](https://github.com/emela-lang/emela/pull/1330)) (by @somnicattus)
- *(codegen-js)* Windows のソースルート外 @external ファイルが file: URL にならないのを直す ([#1499](https://github.com/emela-lang/emela/pull/1499)) (by @somnicattus)
- *(pome)* Pome.toml の依存の書き間違いを，何が違うのかが分かる誤りにする ([#1463](https://github.com/emela-lang/emela/pull/1463)) (by @Nyanziba)
- *(driver)* 同じフォルダで emela test を同時に動かすと，ほかのテストの結果を報告してしまうのを直す ([#1329](https://github.com/emela-lang/emela/pull/1329)) (by @somnicattus)
- *(std)* js の標準入力のバッファが，入力の長さだけ大きくなるのを直す ([#1452](https://github.com/emela-lang/emela/pull/1452)) (by @Nyanziba)
- *(core)* main や @test の最後の式の型が決まらないと，build が失敗するのを直す ([#1481](https://github.com/emela-lang/emela/pull/1481)) (by @Nyanziba)
- *(syntax)* dyn handler のメンバーの実装に書いた effect と，dyn の書き忘れの誤りを 1 件だけにする ([#1764](https://github.com/emela-lang/emela/pull/1764)) (by @somnicattus)
- *(syntax)* handler の `:` を `->` と書き間違えても，誤りを 1 件だけ出す ([#1761](https://github.com/emela-lang/emela/pull/1761)) (by @somnicattus)
- *(syntax)* dyn handler の `->` を `:` と書き間違えても，誤りを 1 件だけ出す ([#1755](https://github.com/emela-lang/emela/pull/1755)) (by @somnicattus)
- *(types)* 名前付き引数の後の位置引数で E1107 の連鎖診断を出さない ([#954](https://github.com/emela-lang/emela/pull/954)) ([#1710](https://github.com/emela-lang/emela/pull/1710)) (by @isoshigi)
- [**breaking**] 空の型パラメータと型引数の [] を構文エラーにする ([#1720](https://github.com/emela-lang/emela/pull/1720)) (by @Allianaab2m)
- *(lsp)* 閉じていない呼び出しの次の行に束縛があっても，補完を出す ([#1532](https://github.com/emela-lang/emela/pull/1532)) (by @Nyanziba)
- E4404 の help を effect を名前で使えるかで選び，release の E4301 の誤りを直す ([#1729](https://github.com/emela-lang/emela/pull/1729)) (by @Allianaab2m)
- *(driver)* E4106 と E4005 の help を，capability と dyn handler の書き方に合わせる ([#1728](https://github.com/emela-lang/emela/pull/1728)) (by @Allianaab2m)
- *(resolve)* 診断に出る Windows の絶対パスを / 区切りにし \\\\?\\ プレフィックスを外す ([#1612](https://github.com/emela-lang/emela/pull/1612)) ([#1692](https://github.com/emela-lang/emela/pull/1692)) (by @isoshigi)
- provide の中で effect の別名から handler member を開いたときの E4404 の help を，従えば通る形にする ([#1718](https://github.com/emela-lang/emela/pull/1718)) (by @Allianaab2m)
- dyn handler の member の準備と release で，受け取った capability を使えるようにする ([#1684](https://github.com/emela-lang/emela/pull/1684)) (by @Allianaab2m)
- *(lsp)* ホバーと型ヒントに，書いていない名前を出さず，項目の handler と型引数を正しい位置と名前で見せる ([#1570](https://github.com/emela-lang/emela/pull/1570)) (by @Nyanziba)
- *(resolve)* CRLF のファイルでも，複数行文字列の改行を LF にする ([#1391](https://github.com/emela-lang/emela/pull/1391)) (by @Nyanziba)
- *(lsp)* 補完の候補を，書きかけの式と本体でも出す ([#1467](https://github.com/emela-lang/emela/pull/1467)) (by @Nyanziba)
- *(types)* 戻り値型や fails を書いた loop 式の中の break がエラーになるのを直す ([#1317](https://github.com/emela-lang/emela/pull/1317)) (by @somnicattus)
- *(types)* [**breaking**] ホストが与える effect の use と，引数の capability を使うコールバックをエラーにする ([#1289](https://github.com/emela-lang/emela/pull/1289)) (by @Allianaab2m)
- *(types)* init の中で by を通して開いた handler member の release の時期と E4405 を直す ([#1779](https://github.com/emela-lang/emela/pull/1779)) (by @Allianaab2m)
- *(types)* 名前で供給した effect の値を，渡した関数が返すのを漏れなく E4405 にする ([#1778](https://github.com/emela-lang/emela/pull/1778)) (by @Allianaab2m)
- *(types)* `uses`・`fails` の順番だけが違う関数型を，同じ型とみなす ([#1630](https://github.com/emela-lang/emela/pull/1630)) (by @Nyanziba)
- *(types)* handler member のitemの型引数の数を数える ([#1651](https://github.com/emela-lang/emela/pull/1651)) ([#1702](https://github.com/emela-lang/emela/pull/1702)) (by @isoshigi)
- *(types)* E3110 の help で同モジュールの fn を修飾なしで案内する ([#1676](https://github.com/emela-lang/emela/pull/1676)) ([#1688](https://github.com/emela-lang/emela/pull/1688)) (by @isoshigi)
- 名前で使った effect の W4003 と E4301 の help を，従えば通る形にする ([#1722](https://github.com/emela-lang/emela/pull/1722)) (by @Allianaab2m)
- *(types)* group の後ろに書いた名前なしの項目を，effect が型に見えないタスクにも届ける ([#1698](https://github.com/emela-lang/emela/pull/1698)) ([#1719](https://github.com/emela-lang/emela/pull/1719)) (by @Allianaab2m)
- *(types)* 宣言した uses の effect が関数型を型引数に持つとき，中の uses・fails も本体と比べる ([#1603](https://github.com/emela-lang/emela/pull/1603)) (by @Nyanziba)
- *(types)* 互いに呼び合う定義の uses を，effect の型引数の中の集合が決まってから，参照する側に足す ([#1623](https://github.com/emela-lang/emela/pull/1623)) (by @Nyanziba)
- *(types)* 関数の値を使う所ごとに E と R を広げ，リストとタプルの中でも和を取る ([#1611](https://github.com/emela-lang/emela/pull/1611)) (by @Nyanziba)
- *(types)* 大きくなり続ける型引数の検査が，型引数の無い深い引数を渡すだけの有限な uses を断るのを直す ([#1619](https://github.com/emela-lang/emela/pull/1619)) (by @Nyanziba)
- *(types)* 束縛した関数をほかでも使ったときの E4405 が，渡した所を指すようにする ([#1598](https://github.com/emela-lang/emela/pull/1598)) (by @Allianaab2m)
- *(types)* 量化された関数型に渡した関数が，受け取った capability を返すのを E4405 にする ([#1380](https://github.com/emela-lang/emela/pull/1380)) (by @bea4dev)
- *(types)* opaque な型の match で，E3102 の例を，余りも不足も無い腕として出す ([#1567](https://github.com/emela-lang/emela/pull/1567)) (by @Nyanziba)
- *(types)* init の中の with の capability を別の名前やフィールドを通して開いた handler member も，その with の終わりで release する ([#1555](https://github.com/emela-lang/emela/pull/1555)) (by @Allianaab2m)
- *(types)* 標準ライブラリの中のメソッド呼び出しと同じ名前の fn で，E3005 になるのを直す ([#1522](https://github.com/emela-lang/emela/pull/1522)) (by @Nyanziba)
- *(types)* uses の推論で型引数が大きくなり続けるとき，check を終わらせて E4301 を出す ([#1547](https://github.com/emela-lang/emela/pull/1547)) (by @Nyanziba)
- *(types)* 自分や同じ組の fn を引数名を付けて呼ぶと，E3103 になるのを直す ([#1369](https://github.com/emela-lang/emela/pull/1369)) (by @bea4dev)
- *(types)* 1 つの集合に型パラメータが 2 つある型（`Node[{ M, R }]`）で，正しいプログラムが E4301，E4302，E3201 になるのを直す ([#1364](https://github.com/emela-lang/emela/pull/1364)) (by @bea4dev)
- *(types)* 必ず合う const を束縛や仮引数のパターンに書いても，E3108 にする ([#1485](https://github.com/emela-lang/emela/pull/1485)) (by @Nyanziba)
- *(types)* opaque な型を定義の外で match したときの E3102 の例に，外から書けないコンストラクタを出さない ([#1486](https://github.com/emela-lang/emela/pull/1486)) (by @Nyanziba)
- *(types)* 量化された関数型を枝に持つ if と match の型を，量化したままにする ([#1379](https://github.com/emela-lang/emela/pull/1379)) (by @bea4dev)
- *(types)* 報告用の型で，集合の中の型引数も解く ([#1381](https://github.com/emela-lang/emela/pull/1381)) (by @somnicattus)
- Never の値に `.名前` や演算子を書くと，check は通るのに build が失敗するのを直す ([#1479](https://github.com/emela-lang/emela/pull/1479)) (by @Nyanziba)
- *(types)* 集合の型パラメータを自分自身に渡す型の宣言が，「not supported yet」になるのを直す ([#1365](https://github.com/emela-lang/emela/pull/1365)) (by @bea4dev)
- *(types)* 組み込み handler の集合の型引数を明示すると E3001 と E3008 になるのを直す ([#1349](https://github.com/emela-lang/emela/pull/1349)) (by @somnicattus)
- *(types)* without_tags が差分集合変数をルートスコープに作り偽の E4405 が出るのを直す ([#1343](https://github.com/emela-lang/emela/pull/1343)) (by @somnicattus)
- *(types)* 集合の型パラメータを持つ型への impl が E3007 になるのを直す ([#1338](https://github.com/emela-lang/emela/pull/1338)) (by @somnicattus)
- *(types)* 要素の型の決まらない List を for の右辺に書くと，余分なエラーが出るのを直す ([#1318](https://github.com/emela-lang/emela/pull/1318)) (by @somnicattus)
- *(types)* [**breaking**] with の項目が自分の effect に置く要求を，同じ with の項目が満たしてしまうのを直す ([#1319](https://github.com/emela-lang/emela/pull/1319)) (by @somnicattus)
- *(core)* 待たない init や release を持つ handler を fn 操作の中で開くと，js で本体が動かないのを直す ([#1312](https://github.com/emela-lang/emela/pull/1312)) (by @somnicattus)
- *(std)* Shape.pattern と Shape.format の第2引数を text にする ([#1656](https://github.com/emela-lang/emela/pull/1656)) ([#1687](https://github.com/emela-lang/emela/pull/1687)) (by @isoshigi)
- *(std)* Number.parse の指数部オーバーフロー時に ParseError.input へ入力全体を入れる ([#1448](https://github.com/emela-lang/emela/pull/1448)) ([#1685](https://github.com/emela-lang/emela/pull/1685)) (by @isoshigi)
- *(std)* create_directory のリンクと末尾スラッシュのエラー種別を揃える ([#1412](https://github.com/emela-lang/emela/pull/1412)) ([#1711](https://github.com/emela-lang/emela/pull/1711)) (by @isoshigi)
- *(core)* releaseビルドでも emela-core のlibテストをコンパイルできるようにする ([#1446](https://github.com/emela-lang/emela/pull/1446)) ([#1683](https://github.com/emela-lang/emela/pull/1683)) (by @isoshigi)
- *(core)* E が型引数の関数で dyn handler を開くと，native と WASM の build が止まるのを直す ([#1737](https://github.com/emela-lang/emela/pull/1737)) (by @Allianaab2m)
- *(core)* dyn handler の member の準備で別の dyn handler を開いても panic しないようにする ([#1733](https://github.com/emela-lang/emela/pull/1733)) (by @Allianaab2m)
- note が，付いた失敗のほかの表示にも出るのを直す ([#1440](https://github.com/emela-lang/emela/pull/1440)) (by @Nyanziba)
- [**breaking**] 型引数が変わる末尾再帰で正しい関数を呼び，単相化が終わらない場合に診断を出す ([#1236](https://github.com/emela-lang/emela/pull/1236)) (by @Nyanziba)
- *(core)* 終わったホストの呼び出しの答えが，中断で捨てられるのを直す ([#1445](https://github.com/emela-lang/emela/pull/1445)) (by @Nyanziba)
- *(std)* js の Tcp で，中断された read の分が消え，直後の操作が defect になるのを直す ([#1450](https://github.com/emela-lang/emela/pull/1450)) (by @Nyanziba)
- *(core)* 呼ばれることのない関数で要る impl の不足を，build の誤りにしない ([#1513](https://github.com/emela-lang/emela/pull/1513)) (by @Nyanziba)
- *(core)* 自分を大きくして含む enum があると，build が終わらないのを直す ([#1540](https://github.com/emela-lang/emela/pull/1540)) (by @Nyanziba)
- show が起こした defect を，Cause.to_string の呼び出しと，後から失敗したタスクの note で受け止める ([#1382](https://github.com/emela-lang/emela/pull/1382)) (by @Nyanziba)
- *(core)* コンパイル時の計算で，文字列の長さと値の大きさを燃料に数える ([#1455](https://github.com/emela-lang/emela/pull/1455)) (by @Nyanziba)
- *(core)* パイプの右のメソッド呼び出しに，`.` の左の値を渡す ([#1378](https://github.com/emela-lang/emela/pull/1378)) (by @bea4dev)
- 中断が届いている task が suspend の外部関数を呼ぶと，js でホストの処理が取り消されないのを直す ([#1313](https://github.com/emela-lang/emela/pull/1313)) (by @somnicattus)
- *(core)* effect 要約で非組み込み Show の文字列補間を may_defect / may_diverge にする ([#1473](https://github.com/emela-lang/emela/pull/1473)) (by @TwoSquirrels)
- *(core)* Type::Handler に宣言と型引数を持たせ，多相再帰 enum の capability フィールドの単相化エラーを直す ([#1348](https://github.com/emela-lang/emela/pull/1348)) (by @somnicattus)
- *(core)* コンパイル時に評価した値を書き戻すとき，集合の型パラメータを含む field があると，型の合わない Core IR になるのを直す ([#1366](https://github.com/emela-lang/emela/pull/1366)) (by @bea4dev)
- *(std)* TestFileSystem で一覧に出ない子があるディレクトリの削除を拒む ([#1251](https://github.com/emela-lang/emela/pull/1251)) (by @Nyanziba)
- *(core)* 関数の値を const に置くと内部エラーになるのを直す ([#1339](https://github.com/emela-lang/emela/pull/1339)) (by @somnicattus)
- *(core)* capability をフィールドに持つ型を，総称の操作，フィールドのないコンストラクタ，レコードの更新で使うと，build が止まるのを直す ([#1331](https://github.com/emela-lang/emela/pull/1331)) (by @somnicattus)
- *(core)* 複数の effect の capability を狭めて引数に渡すと，build が止まることがあるのを直す ([#1333](https://github.com/emela-lang/emela/pull/1333)) (by @somnicattus)
- *(lir)* 到達しない腕に中断があると，native と WASM の build が止まるのを直す ([#1332](https://github.com/emela-lang/emela/pull/1332)) (by @somnicattus)
- *(lir)* Kernel.marks の結果の型を，make の返り値の型にする ([#1315](https://github.com/emela-lang/emela/pull/1315)) (by @somnicattus)
- Bun で，本文のあるリクエストに既定の content-type が付かないのを直す ([#1254](https://github.com/emela-lang/emela/pull/1254)) (by @somnicattus)
- *(core)* 空の evidence を `provide` の土台に代入しない ([#1249](https://github.com/emela-lang/emela/pull/1249)) (by @Allianaab2m)
- *(lir)* 呼ばれない関数でも，待つ関数に渡す仮引数を呼び出し先に持たせる ([#1591](https://github.com/emela-lang/emela/pull/1591)) (by @Nyanziba)
- *(lir)* 借用をやめた引数を渡す，中断しうる呼び出し先の借用もやめる ([#1383](https://github.com/emela-lang/emela/pull/1383)) (by @Nyanziba)
- *(lir)* 0.0 と -0.0 のパターンを 1 つの組にまとめる ([#1460](https://github.com/emela-lang/emela/pull/1460)) (by @Nyanziba)
- *(lir)* 到達性解析が on_defect と on_fail の本体を辿らないのを直す ([#1341](https://github.com/emela-lang/emela/pull/1341)) (by @somnicattus)
- *(lir)* 待つ release が defect で終わった後に unhold が defect で中断されるのを直す ([#1340](https://github.com/emela-lang/emela/pull/1340)) (by @somnicattus)
- *(codegen-js)* HTTP サービスで，続けて送られた要求に順に答え，GET の本文も渡す ([#1549](https://github.com/emela-lang/emela/pull/1549)) (by @Nyanziba)
- *(js)* 値の比較で，別々に作った共有する値も何度もたどらない ([#1526](https://github.com/emela-lang/emela/pull/1526)) (by @Nyanziba)
- *(js)* `Float` を含む値を比べるとき，共有した部分を何度もたどらない ([#1506](https://github.com/emela-lang/emela/pull/1506)) (by @Nyanziba)
- *(codegen-js)* HTTP サービスで，Method に無い method にいつも 405 を返す ([#1436](https://github.com/emela-lang/emela/pull/1436)) (by @Nyanziba)
- *(js)* NaN を含む値を自分自身と比べても等しくしない ([#1390](https://github.com/emela-lang/emela/pull/1390)) (by @Nyanziba)
- *(codegen-js)* 外部グローバル参照がトップレベル名・仮引数・JS 予約語と衝突するのを直す ([#1356](https://github.com/emela-lang/emela/pull/1356)) (by @somnicattus)
- *(js)* 評価が defect になった const を参照するたびに，前の note が積み重なるのを直す ([#1314](https://github.com/emela-lang/emela/pull/1314)) (by @somnicattus)
- *(wasm)* Float の % を丸めずに計算する ([#1385](https://github.com/emela-lang/emela/pull/1385)) (by @Nyanziba)
- *(wasm)* 同じ error を 2 回表示すると落ちるのを直す ([#1279](https://github.com/emela-lang/emela/pull/1279)) (by @Allianaab2m)
- *(native)* オブジェクト確保の大きさを offsetof で求める ([#1299](https://github.com/emela-lang/emela/pull/1299)) ([#1712](https://github.com/emela-lang/emela/pull/1712)) (by @isoshigi)
- *(native)* em_loop_turn が launch 終了後も同じ反復の残りの fd・タイマーコールバックを呼ぶのを直す ([#1500](https://github.com/emela-lang/emela/pull/1500)) (by @somnicattus)
- *(c)* 値持ちの record・tuple を Any へ変換したときのメモリリークを直す ([#1501](https://github.com/emela-lang/emela/pull/1501)) (by @isoshigi)
- *(native)* em_loop_turn の反復開始時点でタイマーの登録順上限を取る ([#1357](https://github.com/emela-lang/emela/pull/1357)) (by @somnicattus)
- *(native)* 負の Float の定数の符号を反転すると，C のコンパイルが失敗するのを直す ([#1316](https://github.com/emela-lang/emela/pull/1316)) (by @somnicattus)
- *(fmt)* 長い並びの整形でスタックオーバーフローにならないようにする ([#1775](https://github.com/emela-lang/emela/pull/1775)) (by @somnicattus)
- *(fmt)* ラムダのパラメータ内コメントで字下げと旧構文変換が壊れないようにする ([#1709](https://github.com/emela-lang/emela/pull/1709)) (by @isoshigi)
- *(fmt)* 区切り直後のコメントで内部エラーにならないようにする ([#1652](https://github.com/emela-lang/emela/pull/1652)) ([#1708](https://github.com/emela-lang/emela/pull/1708)) (by @isoshigi)
- *(fmt)* 長いmatch腕・guard・with の整形を1回で安定させる ([#1671](https://github.com/emela-lang/emela/pull/1671)) ([#1704](https://github.com/emela-lang/emela/pull/1704)) (by @isoshigi)
- *(fmt)* 複数行文字列の中の，改行の一部ではない CR を残す ([#1458](https://github.com/emela-lang/emela/pull/1458)) (by @Nyanziba)
- *(fmt)* 入れ子のパイプの後の match で，時間が段ごとに 2 倍になるのを直す ([#1461](https://github.com/emela-lang/emela/pull/1461)) (by @Nyanziba)
- *(fmt)* 無名関数の本体の外側の波括弧を外すとき，その行のコメントで整形が止まるのを直す ([#1334](https://github.com/emela-lang/emela/pull/1334)) (by @somnicattus)
- *(cli)* 主位置のない診断の見出しをラベルのバイト位置で出す ([#1673](https://github.com/emela-lang/emela/pull/1673)) ([#1714](https://github.com/emela-lang/emela/pull/1714)) (by @isoshigi)
- *(cli)* emela doctor のprobeでruntimeのincludeの条件を保つ ([#1210](https://github.com/emela-lang/emela/pull/1210)) ([#1701](https://github.com/emela-lang/emela/pull/1701)) (by @isoshigi)
- *(cli)* emela new の1文字名のhelpで型パラメータである理由を示す ([#1091](https://github.com/emela-lang/emela/pull/1091)) ([#1694](https://github.com/emela-lang/emela/pull/1694)) (by @isoshigi)
- *(lsp)* E2115・E4017 の quick fix の TextEdit 重複・末尾カンマ・タイトルを直す ([#1297](https://github.com/emela-lang/emela/pull/1297)) ([#1689](https://github.com/emela-lang/emela/pull/1689)) (by @isoshigi)
- *(types)* builtin trait の必須メソッド欠落に E3301 を出す ([#1647](https://github.com/emela-lang/emela/pull/1647)) ([#1703](https://github.com/emela-lang/emela/pull/1703)) (by @isoshigi)
- *(driver)* emela run の running 行で組み立てたパスを / 区切りに表示する ([#1613](https://github.com/emela-lang/emela/pull/1613)) ([#1693](https://github.com/emela-lang/emela/pull/1693)) (by @isoshigi)
- *(lsp)* 名前の変更が，省略形・ラベル・handler member・カーソルの下でない名前で，プログラムを壊すのを直す ([#1465](https://github.com/emela-lang/emela/pull/1465)) (by @Nyanziba)
- *(lsp)* シグネチャヘルプと引数のラベルを，カーソルを含むいちばん内側の呼び出しから正しく取る ([#1581](https://github.com/emela-lang/emela/pull/1581)) (by @Nyanziba)
- *(driver)* emela new が，使えない source path の Pome を作らないようにする ([#1434](https://github.com/emela-lang/emela/pull/1434)) (by @Nyanziba)
- *(driver)* EMELA_LIB_DIR の親を検索できないとき，E9001 でなく E9002 を出す ([#1528](https://github.com/emela-lang/emela/pull/1528)) (by @Allianaab2m)
- *(driver)* 改ページや U+2028 の後で，診断の行番号がずれるのを直す ([#1457](https://github.com/emela-lang/emela/pull/1457)) (by @Nyanziba)
- *(lsp)* 定義を指す名前のホバーに，周りの式の型でなく定義を出す ([#1472](https://github.com/emela-lang/emela/pull/1472)) (by @Nyanziba)
- *(lsp)* quick fix で，ローカル関数の節・省略形の引数・import の行を正しく直す ([#1474](https://github.com/emela-lang/emela/pull/1474)) (by @Nyanziba)
- *(lsp)* 引数の位置を字句で数え，行末の選択と help の文を直す ([#1475](https://github.com/emela-lang/emela/pull/1475)) (by @Nyanziba)
- *(cli)* emela new で変換後の名前に小文字が必要なことを伝える ([#1361](https://github.com/emela-lang/emela/pull/1361)) (by @Nyanziba)
- *(lsp)* 同梱のソースの写しを作り直すとき，シンボリックリンクの先を消さない ([#1433](https://github.com/emela-lang/emela/pull/1433)) (by @Nyanziba)
- *(pome)* Windows でキャッシュのディレクトリに read-only 属性を付けない ([#1614](https://github.com/emela-lang/emela/pull/1614)) ([#1691](https://github.com/emela-lang/emela/pull/1691)) (by @isoshigi)

### Other

- 構文解析，名前解決，整形とコード生成の回帰テストを追加する ([#1697](https://github.com/emela-lang/emela/pull/1697)) (by @Nyanziba)
- *(std)* native でも，長い 1 行の改行を 1 バイトにつき 1 度だけ探す ([#1596](https://github.com/emela-lang/emela/pull/1596)) (by @Nyanziba)
- *(js)* 誰も使わない関数とコンストラクタを，出力に書かない ([#1504](https://github.com/emela-lang/emela/pull/1504)) (by @Nyanziba)
- *(driver)* import で届かない標準ライブラリを読まない ([#1432](https://github.com/emela-lang/emela/pull/1432)) (by @Nyanziba)
- コア解析キャッシュ・重複ビルド削減・ターゲット別分割とBun除外でテストを高速化する ([#1373](https://github.com/emela-lang/emela/pull/1373)) (by @Nyanziba)
- *(core)* コンパイル時に分かる handler の操作を直接呼び出しにする ([#1328](https://github.com/emela-lang/emela/pull/1328)) (by @Allianaab2m)
- Bun のテストで，emela-cli の C と WASM の検証を繰り返さない ([#1282](https://github.com/emela-lang/emela/pull/1282)) (by @somnicattus)
- *(driver)* 字句とモジュールの境界で，診断のコードと位置を確かめる ([#1583](https://github.com/emela-lang/emela/pull/1583)) (by @Nyanziba)
- コメントと文書の，今の仕様や実装と合わない記述を直す ([#1563](https://github.com/emela-lang/emela/pull/1563)) (by @somnicattus)
- *(syntax)* 構文解析で，字句ごとの行頭探しと木の余分な走査をやめる ([#1425](https://github.com/emela-lang/emela/pull/1425)) (by @Nyanziba)
- Rust 1.95 の Clippy で指摘される分岐を整理する ([#1359](https://github.com/emela-lang/emela/pull/1359)) (by @Nyanziba)
- 使わない標準ライブラリを，型検査や lowering のテストで読まない ([#1443](https://github.com/emela-lang/emela/pull/1443)) (by @Nyanziba)
- *(resolve)* フォルダの一覧から，項目の種類を読む ([#1477](https://github.com/emela-lang/emela/pull/1477)) (by @Nyanziba)
- *(types)* match の網羅性と型引数の更新，エラー集合，既定実装の境界を調べる ([#1578](https://github.com/emela-lang/emela/pull/1578)) (by @Nyanziba)
- *(types)* 標準ライブラリの本体の型を，プロセスで1回だけ推論する ([#1524](https://github.com/emela-lang/emela/pull/1524)) (by @Nyanziba)
- *(core)* scheduler のファイバーを，木ではなくリストで持つ ([#1508](https://github.com/emela-lang/emela/pull/1508)) (by @Nyanziba)
- *(types)* 型検査の表を，番号を16個ずつ区切ったページで持つ ([#1554](https://github.com/emela-lang/emela/pull/1554)) (by @Nyanziba)
- *(types)* 推論した本体の型を，作り直さずに移す ([#1442](https://github.com/emela-lang/emela/pull/1442)) (by @Nyanziba)
- *(types)* 型変数をたどるときに，型を複製しない ([#1439](https://github.com/emela-lang/emela/pull/1439)) (by @Nyanziba)
- *(std)* Std.Bytes の hex・Base64 変換で中間リストを作らない ([#1776](https://github.com/emela-lang/emela/pull/1776)) (by @TwoSquirrels)
- *(lir)* scheduler の task と Queue の確保を減らす ([#1766](https://github.com/emela-lang/emela/pull/1766)) (by @Allianaab2m)
- *(std)* Std.Json と Std.Dynamic.Number で String を Bytes に変換せず直接読む ([#1769](https://github.com/emela-lang/emela/pull/1769)) (by @Allianaab2m)
- *(ir)* consolidate IR optimization stack (#1502, #1534-#1538, #1604-#1606) ([#1641](https://github.com/emela-lang/emela/pull/1641)) (by @Nyanziba)
- *(core)* ガード節の失敗も escape 消去の対象にする ([#1615](https://github.com/emela-lang/emela/pull/1615)) (by @TwoSquirrels)
- *(core)* 失敗しうる関数を δ・β・escape 消去・エラー沈降で最適化する ([#1608](https://github.com/emela-lang/emela/pull/1608)) (by @TwoSquirrels)
- *(driver)* 固定シードで生成した式を3ターゲットで最適化の有無を変えて検査する ([#1585](https://github.com/emela-lang/emela/pull/1585)) (by @Nyanziba)
- *(core)* 融合則と簡約規則のテストで，同じ入力の lowering を一度で済ませる ([#1571](https://github.com/emela-lang/emela/pull/1571)) (by @Nyanziba)
- *(codegen)* コメントに残った仕様の章の番号を，節の名前に直す ([#1616](https://github.com/emela-lang/emela/pull/1616)) (by @somnicattus)
- *(core)* δ簡約で引数を移し，効果解析で変化のあった関数の呼び出し元だけを再訪する ([#1599](https://github.com/emela-lang/emela/pull/1599)) (by @Nyanziba)
- *(core)* emela test でコンパイル時に評価するステップ数を抑える ([#1589](https://github.com/emela-lang/emela/pull/1589)) (by @Nyanziba)
- *(std)* List の並べ替えを，1要素ずつのリストではなく，2要素の組から始める ([#1489](https://github.com/emela-lang/emela/pull/1489)) (by @Nyanziba)
- *(core)* 標準ライブラリの定義を，全定義をたどらずに名前で探す ([#1553](https://github.com/emela-lang/emela/pull/1553)) (by @Nyanziba)
- *(codegen-js)* 中断しうるラムダを，外に出したジェネレータを呼ぶ矢印関数にする ([#1511](https://github.com/emela-lang/emela/pull/1511)) (by @Nyanziba)
- *(core)* Core IR の検査で，引数の型の一覧を作らない ([#1550](https://github.com/emela-lang/emela/pull/1550)) (by @Nyanziba)
- *(codegen-c)* 同じ中身になる複製を，1つの C の関数にまとめる ([#1466](https://github.com/emela-lang/emela/pull/1466)) (by @Nyanziba)
- *(core)* Exit.attempt だけのプログラムから scheduler を外す ([#1503](https://github.com/emela-lang/emela/pull/1503)) (by @Nyanziba)
- *(core)* scheduler の関数のうち，ターゲットがこのプログラムで呼ぶものだけを残す ([#1507](https://github.com/emela-lang/emela/pull/1507)) (by @Nyanziba)
- *(core)* ζ 簡約を，関数の本体を 1 回たどるだけにする ([#1438](https://github.com/emela-lang/emela/pull/1438)) (by @Nyanziba)
- *(core)* 書き換えなかったパスの後で IR を検証しない ([#1413](https://github.com/emela-lang/emela/pull/1413)) (by @Nyanziba)
- *(core)* string_concat の法則が，連結でない式も複製していたのを直す ([#1392](https://github.com/emela-lang/emela/pull/1392)) (by @Nyanziba)
- *(core)* 合成できる呼び出しがないモジュールでは，パイプライン融合の法則を動かさない ([#1387](https://github.com/emela-lang/emela/pull/1387)) (by @Nyanziba)
- *(lir)* 参照フィールドの SRA とフィールド読み出し巻き上げで直積型の不要コピーを消す ([#1431](https://github.com/emela-lang/emela/pull/1431)) (by @TwoSquirrels)
- *(core)* 作られない値を扱うコードを，scheduler を持つプログラムから消す ([#1497](https://github.com/emela-lang/emela/pull/1497)) (by @Nyanziba)
- *(std)* Std.Map.union を木の split / link 結合にする ([#1377](https://github.com/emela-lang/emela/pull/1377)) (by @TwoSquirrels)
- *(core)* 値にならない式を，コンパイル時に評価しない ([#1483](https://github.com/emela-lang/emela/pull/1483)) (by @Nyanziba)
- *(core)* 使わない handler を落とし，待たない program から scheduler を外す ([#1376](https://github.com/emela-lang/emela/pull/1376)) (by @Allianaab2m)
- *(core)* loop::split_vars でタプルとレコードのループ変数を分解する ([#1345](https://github.com/emela-lang/emela/pull/1345)) (by @TwoSquirrels)
- *(std)* Std.Json の UTF-8 の再検査を省き，Bytes の読み取りを借用にする ([#1325](https://github.com/emela-lang/emela/pull/1325)) (by @Allianaab2m)
- *(std)* Std.Json と Std.Dynamic.Number を Bytes 走査で高速化する ([#1311](https://github.com/emela-lang/emela/pull/1311)) (by @TwoSquirrels)
- *(codegen)* 使い終わる先頭文字列への append・concat を native と WASM で in-place 成長させる ([#1624](https://github.com/emela-lang/emela/pull/1624)) (by @TwoSquirrels)
- *(lir)* borrow_call の keep が owned に戻ることの検査を復元する ([#1617](https://github.com/emela-lang/emela/pull/1617)) (by @Nyanziba)
- *(lir)* defect で抜ける道の release の写しを，with ごとに1つにする ([#1487](https://github.com/emela-lang/emela/pull/1487)) (by @Nyanziba)
- *(lir)* ownership 解析の事実をビット列で持つ ([#1476](https://github.com/emela-lang/emela/pull/1476)) (by @Nyanziba)
- *(lir)* 生存と所有の解析を，答えを使う関数でだけ行う ([#1437](https://github.com/emela-lang/emela/pull/1437)) (by @Nyanziba)
- *(lir)* 最適化のパスが書き換えた関数だけを検証する ([#1435](https://github.com/emela-lang/emela/pull/1435)) (by @Nyanziba)
- *(lir)* match で取り出した値のセルを使い回す ([#1326](https://github.com/emela-lang/emela/pull/1326)) (by @Allianaab2m)
- *(js)* let や分岐をまたぐ Array.set もループ内で in-place にする ([#1620](https://github.com/emela-lang/emela/pull/1620)) (by @TwoSquirrels)
- *(js)* フィールドのないコンストラクタや空リストとの比較を，$eq を呼ばず直接比べる ([#1607](https://github.com/emela-lang/emela/pull/1607)) (by @TwoSquirrels)
- *(js)* 待つかもしれない呼び出しの判定を，呼び出した場所でする ([#1514](https://github.com/emela-lang/emela/pull/1514)) (by @Nyanziba)
- *(js)* 空の証拠表を null にする ([#1492](https://github.com/emela-lang/emela/pull/1492)) (by @Nyanziba)
- *(js)* リストのセルを，配列を経ずに直接書く ([#1491](https://github.com/emela-lang/emela/pull/1491)) (by @Nyanziba)
- *(codegen)* JS のローカル・一時変数の番号を関数ごとに振り，C スナップショットの連番を正規化する ([#1352](https://github.com/emela-lang/emela/pull/1352)) (by @somnicattus)
- *(js)* 入れ子の Array.set をループの中で in-place で書く ([#1323](https://github.com/emela-lang/emela/pull/1323)) (by @Allianaab2m)
- 実際の時計の数ミリ秒の差で順番が決まるテストを直す ([#1307](https://github.com/emela-lang/emela/pull/1307)) (by @Allianaab2m)
- *(wasm)* 参照と値が混ざるタプルの返り値のテストを追加する ([#1753](https://github.com/emela-lang/emela/pull/1753)) (by @Allianaab2m)
- *(codegen-wasm)* 中身が同じ関数を，1つにまとめて出力する ([#1527](https://github.com/emela-lang/emela/pull/1527)) (by @Nyanziba)
- *(codegen-wasm)* 参照の多い値から1つだけ取り出すとき，残りの解放をランタイムに任せる ([#1533](https://github.com/emela-lang/emela/pull/1533)) (by @Nyanziba)
- Bun のテストから JS ホストを起動しないテストを外す ([#1243](https://github.com/emela-lang/emela/pull/1243)) (by @somnicattus)
- *(codegen-c)* list_costs の sanitizer つきのビルドだけ，最適化する ([#1464](https://github.com/emela-lang/emela/pull/1464)) (by @Nyanziba)
- *(codegen-c)* 最適化しない素のビルドを，sanitizer つきのビルドと別に作らない ([#1490](https://github.com/emela-lang/emela/pull/1490)) (by @Nyanziba)
- *(codegen-c)* 初期化中の中断とレイヤーの部分上書きで解放順を検査する ([#1582](https://github.com/emela-lang/emela/pull/1582)) (by @Nyanziba)
- *(codegen-c)* tests/programs の素のビルドをやめ，sanitizer つきだけにする ([#1393](https://github.com/emela-lang/emela/pull/1393)) (by @Nyanziba)
- WASMの応答順を直接検査し、Cの試験で不要なソース出力を省く ([#1362](https://github.com/emela-lang/emela/pull/1362)) (by @Nyanziba)
- *(codegen-c)* 参照の多い値から1つだけ取り出すとき，残りの解放をランタイムに任せる ([#1541](https://github.com/emela-lang/emela/pull/1541)) (by @Nyanziba)
- *(codegen-c)* sanitizer つきのビルドで，スロットの検査を関数にまとめる ([#1456](https://github.com/emela-lang/emela/pull/1456)) (by @Nyanziba)
- 走っていないテストと，手元・CI の道具の不具合を直す ([#1564](https://github.com/emela-lang/emela/pull/1564)) (by @somnicattus)
- *(driver)* wasm_parity から，.expected と比べているプログラムを除く ([#1462](https://github.com/emela-lang/emela/pull/1462)) (by @Nyanziba)
- *(native)* C ランタイムの Unicode のソースを連結せず #include で取り込む ([#1291](https://github.com/emela-lang/emela/pull/1291)) (by @yaito3014)
- *(c)* 箱の値の取り出しと整数の文字列化を速くする ([#1324](https://github.com/emela-lang/emela/pull/1324)) (by @Allianaab2m)
- *(fmt)* 性質テストの期待値を，入力ごとに一度だけ作る ([#1494](https://github.com/emela-lang/emela/pull/1494)) (by @Nyanziba)
- *(fmt)* 整形しても変わらない入力では，出力の検査を省く ([#1493](https://github.com/emela-lang/emela/pull/1493)) (by @Nyanziba)
- *(driver)* 待たないプログラムでは，スケジューラを読まない ([#1451](https://github.com/emela-lang/emela/pull/1451)) (by @Nyanziba)
- *(lsp)* 同じ解析結果の型ヒントをスクロール時に再利用する ([#1360](https://github.com/emela-lang/emela/pull/1360)) (by @Nyanziba)
- PR では，コーパスの JS と C の突き合わせを .expected との比較に替える ([#1395](https://github.com/emela-lang/emela/pull/1395)) (by @Nyanziba)
- *(driver)* @test・@key・@tag の無いモジュールでは，構文木をたどらない ([#1470](https://github.com/emela-lang/emela/pull/1470)) (by @Nyanziba)
- *(driver)* JS host の版の確認を，1つのプロセスで1回にする ([#1459](https://github.com/emela-lang/emela/pull/1459)) (by @Nyanziba)
- *(driver)* 診断を 1 件描画するたびに全ソースを複製しないようにする ([#1269](https://github.com/emela-lang/emela/pull/1269)) (by @Allianaab2m)
- Bun の parity テストではコーパスを C 再ビルドせず .expected と比べる ([#1262](https://github.com/emela-lang/emela/pull/1262)) (by @somnicattus)
- *(driver)* emela-driver のネイティブテストで emela_runtime.o をキャッシュして使い回す ([#1261](https://github.com/emela-lang/emela/pull/1261)) (by @somnicattus)

## [0.29.3](https://github.com/emela-lang/emela/compare/v0.29.2...v0.29.3) - 2026-12-26

### Added

- with と layer の項目で，何かを作る・走らせるものに () を書けるようにする ([#1241](https://github.com/emela-lang/emela/pull/1241)) (by @Allianaab2m)
- emela build / run / test に --profile を足し，時間の使われ方を Emela の関数ごとに出す ([#1205](https://github.com/emela-lang/emela/pull/1205)) (by @Allianaab2m)

### Fixed

- *(resolve)* 有効にしていない experimental の名前を「did you mean」で勧めないようにする ([#1225](https://github.com/emela-lang/emela/pull/1225)) (by @Nyanziba)
- *(types)* 有効にしていない experimental の関数を method call と補完から隠す ([#1173](https://github.com/emela-lang/emela/pull/1173)) (by @Nyanziba)
- *(types)* 同じ with の初期化順で，推論した型引数と task の capability による依存を見落とさないようにする ([#1160](https://github.com/emela-lang/emela/pull/1160)) (by @somnicattus)
- *(types)* テストで位置のない型診断を捨てず，エラータグ経由の E4405 に位置を付ける ([#1159](https://github.com/emela-lang/emela/pull/1159)) (by @somnicattus)
- *(types)* 要素が 2 つに満たないタプルで型検査が panic しないようにする ([#1155](https://github.com/emela-lang/emela/pull/1155)) (by @somnicattus)
- *(wasm)* Std.FileSystem が読み込みに使ったメモリを返すようにする ([#1229](https://github.com/emela-lang/emela/pull/1229)) (by @Nyanziba)
- State.run の body に if や match を直に書いても，選んだ関数の失敗と中断を見落とさないようにする ([#1211](https://github.com/emela-lang/emela/pull/1211)) (by @Nyanziba)
- *(core)* accept branches that share a binder when a copy is renamed ([#1187](https://github.com/emela-lang/emela/pull/1187)) (by @Nyanziba)
- *(core)* 型パラメータを型引数に含む capability のフィールドを単相化できるようにする ([#1165](https://github.com/emela-lang/emela/pull/1165)) (by @Allianaab2m)
- *(core)* 型パラメータを持つ handler の loop と local fn に，handler の型パラメータを引き継ぐ ([#1163](https://github.com/emela-lang/emela/pull/1163)) (by @Allianaab2m)
- *(lir)* 腕の多い match で ownership の解析がデバッグ版を止めないようにする ([#1222](https://github.com/emela-lang/emela/pull/1222)) (by @Nyanziba)
- *(js)* ループを抜ける式の `Array.set` で，前の配列を書き換えないようにする ([#1186](https://github.com/emela-lang/emela/pull/1186)) (by @Nyanziba)
- 中断された呼び出し側が，操作の実装の release が終わるのを待つようにする ([#1158](https://github.com/emela-lang/emela/pull/1158)) (by @Allianaab2m)
- tasks.start に渡した関数が，数だけのレコードや組を返しても，native と WASM が落ちないようにする ([#1213](https://github.com/emela-lang/emela/pull/1213)) (by @Nyanziba)
- *(core)* 値で持つレコードを引数に取る状態機械の resume 関数で，空の値を複合リテラルで書く ([#1164](https://github.com/emela-lang/emela/pull/1164)) (by @Allianaab2m)
- *(driver)* native の build で Float の積と和を 1 回の丸めにまとめさせない ([#1184](https://github.com/emela-lang/emela/pull/1184)) (by @Nyanziba)

### Other

- *(lir)* 配列のループを，確認の要らない回だけ別のループで回す ([#1188](https://github.com/emela-lang/emela/pull/1188)) (by @Nyanziba)
- Bytes.get をすぐに match か Option.or で読むとき，Option を作らないようにする ([#1203](https://github.com/emela-lang/emela/pull/1203)) (by @Nyanziba)
- Array.repeat で，配列に写すだけのリストを作らないようにする ([#1202](https://github.com/emela-lang/emela/pull/1202)) (by @Nyanziba)
- *(core)* 配列の演算の連なりを 1 つのループにまとめる ([#1197](https://github.com/emela-lang/emela/pull/1197)) (by @Allianaab2m)
- 数値だけの Option を持ち回る fold で，箱を作らないようにする ([#1196](https://github.com/emela-lang/emela/pull/1196)) (by @Allianaab2m)
- Array の走査と並べ替えで，リストと箱を作らないようにする ([#1175](https://github.com/emela-lang/emela/pull/1175)) (by @Nyanziba)
- *(lir)* 捕獲した配列を確認つきで読むとき，要素ごとに参照カウントを増減しないようにする ([#1189](https://github.com/emela-lang/emela/pull/1189)) (by @Nyanziba)
- *(js)* $scmp を charCodeAt ベースにして割り当てをなくす ([#1223](https://github.com/emela-lang/emela/pull/1223)) (by @TwoSquirrels)
- *(js)* ループで持ち回る Float を，V8 が数のまま持てるようにする ([#1204](https://github.com/emela-lang/emela/pull/1204)) (by @Nyanziba)
- *(c)* Float.to_string の桁数を 15 桁から試す ([#1227](https://github.com/emela-lang/emela/pull/1227)) (by @Nyanziba)
- *(driver)* profile の E9104 のテストが -O2 で終わらないのを直す ([#1217](https://github.com/emela-lang/emela/pull/1217)) (by @Allianaab2m)

## [0.29.2](https://github.com/emela-lang/emela/compare/v0.29.1...v0.29.2) - 2026-12-19

### Added

- impl と handler の fn の仮引数をパターンにし，型を書けるようにする ([#1133](https://github.com/emela-lang/emela/pull/1133)) (by @somnicattus)
- with の項目の並びを括弧で囲み，複数行に書けるようにする ([#1053](https://github.com/emela-lang/emela/pull/1053)) (by @somnicattus)
- parameters and handler members for layers ([#1055](https://github.com/emela-lang/emela/pull/1055)) (by @somnicattus)
- 実験的機能 option-error-operators で後置 ! と ? を書けるようにする ([#1096](https://github.com/emela-lang/emela/pull/1096)) (by @Allianaab2m)
- variant を enum の名前で修飾して書ける（Kind.Whitespace） ([#1147](https://github.com/emela-lang/emela/pull/1147)) (by @Allianaab2m)
- 実験的機能 option-error-operators の後置 ! と ? を Option と Result に限る ([#1146](https://github.com/emela-lang/emela/pull/1146)) (by @somnicattus)
- 符号なし整数型 UInt8，UInt，UInt64 を experimental feature unsigned-int で書ける ([#1118](https://github.com/emela-lang/emela/pull/1118)) (by @Allianaab2m)
- *(native)* count and split grapheme clusters ([#1093](https://github.com/emela-lang/emela/pull/1093)) (by @Allianaab2m)

### Fixed

- *(types)* 無名関数の仮引数注釈を反変かつ Never の特別扱いなしで照合する ([#1136](https://github.com/emela-lang/emela/pull/1136)) (by @somnicattus)
- *(types)* 量化関数型と非量化関数型の照合で variance を反映する ([#1144](https://github.com/emela-lang/emela/pull/1144)) (by @somnicattus)
- *(types)* effect の型パラメータの種別を effect 全体から決め，handler member の E4009 の見逃しと単一エラー型の誤分類を直す ([#1128](https://github.com/emela-lang/emela/pull/1128)) (by @somnicattus)
- *(types)* 自身を型引数に含む集合の解決で無限再帰せず，E4405 か E3002 を出す ([#1127](https://github.com/emela-lang/emela/pull/1127)) (by @Allianaab2m)
- *(types)* substitute capability sets for handler init arguments inside layers ([#1114](https://github.com/emela-lang/emela/pull/1114)) (by @somnicattus)
- *(types)* 局所 fn の仮引数が集合を持つときも，書いた uses と宣言した fails を本体に守らせる ([#1115](https://github.com/emela-lang/emela/pull/1115)) (by @somnicattus)
- *(types)* handler member の効果に handler が実装できない effect や重なる組を書くと E4003・E4012 にする ([#1116](https://github.com/emela-lang/emela/pull/1116)) (by @somnicattus)
- *(lsp)* init の中のシグネチャヘルプで capability 引数の集合を仮引数名で示す ([#1102](https://github.com/emela-lang/emela/pull/1102)) (by @somnicattus)
- *(lsp)* handler と init・inner handler 内の hover で capability 仮引数名と型パラメータ名を示す ([#1076](https://github.com/emela-lang/emela/pull/1076)) (by @somnicattus)
- *(types)* 型パラメータを持つ effect の handler member の capability 引数を，inner handler の init と同じ番号で比べる ([#1072](https://github.com/emela-lang/emela/pull/1072)) ([#1075](https://github.com/emela-lang/emela/pull/1075)) (by @somnicattus)
- *(types)* init の中で capability を通して開く handler member に引数名を書ける ([#1064](https://github.com/emela-lang/emela/pull/1064)) ([#1068](https://github.com/emela-lang/emela/pull/1068)) (by @somnicattus)
- *(fmt)* 幅を超える行でも空の引数列 `()` を2行に割らない ([#1094](https://github.com/emela-lang/emela/pull/1094)) (by @Allianaab2m)
- *(lsp)* init の中で capability を通して開く handler member にシグネチャヘルプと引数名の補完を出す ([#1073](https://github.com/emela-lang/emela/pull/1073)) (by @somnicattus)

### Other

- update Cargo.lock dependencies
- spec/ の正本を emela-lang/spec に移し，ここの spec/ と tools/spec を読み取り専用の写しにする ([#1112](https://github.com/emela-lang/emela/pull/1112)) (by @Allianaab2m)
- fuse list pipelines, make runtime queues and appends linear, evaluate closed expressions at compile time ([#1111](https://github.com/emela-lang/emela/pull/1111)) (by @Allianaab2m)
- *(core)* drop loop variables that every recur passes back unchanged ([#1107](https://github.com/emela-lang/emela/pull/1107)) (by @Allianaab2m)
- *(core)* replace a reference to a literal const by the literal ([#1104](https://github.com/emela-lang/emela/pull/1104)) (by @Allianaab2m)
- *(core)* share the built-in Show type set ([#1028](https://github.com/emela-lang/emela/pull/1028)) (by @isoshigi)
- *(lir)* keep a borrow that removes a caller's dup ([#1108](https://github.com/emela-lang/emela/pull/1108)) (by @Allianaab2m)
- *(lir)* treat read-only builtin arguments as reads in the borrow facts ([#1106](https://github.com/emela-lang/emela/pull/1106)) (by @Allianaab2m)
- emit a shift by a constant amount without a defect test ([#1105](https://github.com/emela-lang/emela/pull/1105)) (by @Allianaab2m)
- *(native)* inline the ready path of em_const_enter ([#1103](https://github.com/emela-lang/emela/pull/1103)) (by @Allianaab2m)

## [0.29.1](https://github.com/emela-lang/emela/compare/v0.29.0...v0.29.1) - 2026-12-12

### Added

- LSP で bundled core と std の定義へ飛べる ([#982](https://github.com/emela-lang/emela/pull/982)) (by @Allianaab2m)
- handler の値は init の中で Self で作り，名前で作る書き方を非推奨にする ([#979](https://github.com/emela-lang/emela/pull/979)) (by @Allianaab2m)
- 0.30 から予約語になる語を識別子に使うと W1001 で警告する ([#1056](https://github.com/emela-lang/emela/pull/1056)) (by @somnicattus)
- 名前のない項目と by の右で handler member を開ける ([#1033](https://github.com/emela-lang/emela/pull/1033)) (by @somnicattus)
- match と escape の arm の guard を where で書けるようにする ([#977](https://github.com/emela-lang/emela/pull/977)) (by @Allianaab2m)
- ループ式 loop name(p: e) { ... } を書ける ([#978](https://github.com/emela-lang/emela/pull/978)) (by @Allianaab2m)
- Instant.parse で秒を含むオフセットを読めるようにする ([#990](https://github.com/emela-lang/emela/pull/990)) (by @somnicattus)
- *(lsp)* handler の足りない operation と init，パターンのフィールドを埋め，到達しない arm と使われない derive を消す quick fix を出す ([#984](https://github.com/emela-lang/emela/pull/984)) (by @Allianaab2m)

### Fixed

- *(driver)* E2110 の help で非推奨の use E 式ではなくケイパビリティ型 use E を案内する ([#1062](https://github.com/emela-lang/emela/pull/1062)) (by @somnicattus)
- *(types)* capability を通して開く handler member の init の capability 引数に，開くたびに新しい集合を与える ([#1065](https://github.com/emela-lang/emela/pull/1065)) ([#1070](https://github.com/emela-lang/emela/pull/1070)) (by @somnicattus)
- *(types)* && や || の式全体が match の対象になったとき，優先順位を伝える診断を1つだけ出す ([#931](https://github.com/emela-lang/emela/pull/931)) ([#951](https://github.com/emela-lang/emela/pull/951)) (by @Allianaab2m)
- *(core)* bound loop unswitching and reach its fixed point in one pass ([#1013](https://github.com/emela-lang/emela/pull/1013)) (by @isoshigi)
- *(core)* include trait impls in effect summaries ([#1011](https://github.com/emela-lang/emela/pull/1011)) (by @isoshigi)
- *(core)* stop nested-loop bounds from using an early outer round ([#1010](https://github.com/emela-lang/emela/pull/1010)) (by @isoshigi)
- *(lir)* tighten rc verifier, handler reachability and drop-point docs ([#1015](https://github.com/emela-lang/emela/pull/1015)) (by @isoshigi)
- *(lir)* show_list を List.join で一括連結し，O(n²) の連結と WASM の OOM を防ぐ ([#961](https://github.com/emela-lang/emela/pull/961)) (by @somnicattus)
- *(js)* Immediate な R の中の Deferred，Semaphore，Queue の待ちで panic しないようにする ([#943](https://github.com/emela-lang/emela/pull/943)) (by @Allianaab2m)
- *(wasm)* compute string lengths in 64 bits ([#1014](https://github.com/emela-lang/emela/pull/1014)) (by @isoshigi)
- *(wasm)* open-at の flags オフセットを Canonical ABI に合わせ，Windows のディレクトリ書き込みを IsADirectory に分類する ([#993](https://github.com/emela-lang/emela/pull/993)) (by @somnicattus)
- *(wasm)* G_FREE の隣接ブロック結合と後ろからの分割を行い，バッファ伸長ループの O(n²) OOM を防ぐ ([#997](https://github.com/emela-lang/emela/pull/997)) (by @somnicattus)
- *(driver)* E2106 の help で非推奨の (use E).op(...) ではなくエフェクト別名を案内する ([#994](https://github.com/emela-lang/emela/pull/994)) (by @somnicattus)

### Other

- Windows 環境でワークスペースのテストと clippy が通るようにする ([#995](https://github.com/emela-lang/emela/pull/995)) (by @somnicattus)
- *(driver)* テストをテーマごとのディレクトリにまとめ，diagnostics.rs と run.rs を分ける ([#919](https://github.com/emela-lang/emela/pull/919)) (by @Allianaab2m)
- driver と cli のフィールドの漏れと actions の循環を直す ([#912](https://github.com/emela-lang/emela/pull/912)) (by @Allianaab2m)
- *(syntax)* local fn の文法を grammar に移し，閉包の引数リストの状態を Parser の中に閉じる ([#923](https://github.com/emela-lang/emela/pull/923)) (by @Allianaab2m)
- *(resolve)* lower を resolve の子モジュールにし，型・式とパターン・文字列のファイルに分ける ([#926](https://github.com/emela-lang/emela/pull/926)) (by @Allianaab2m)
- *(resolve)* lowering が Resolver のフィールドに直に触らず，HIR を Resolver のメソッドで読み書きするようにする ([#925](https://github.com/emela-lang/emela/pull/925)) (by @Allianaab2m)
- *(resolve)* HOST_EFFECTS を hir に，shown_path を diagnostic に移し，モジュールの循環をなくす ([#924](https://github.com/emela-lang/emela/pull/924)) (by @Allianaab2m)
- uses 節を古い名前 use で呼んでいる文言を直す ([#1059](https://github.com/emela-lang/emela/pull/1059)) (by @somnicattus)
- ガード，`!` の被演算子，assert の式が期待される型 Bool の位置であることを確かめる ([#1031](https://github.com/emela-lang/emela/pull/1031)) (by @somnicattus)
- *(lsp)* 読んだファイルが変わらない間は check の結果を使い回す ([#940](https://github.com/emela-lang/emela/pull/940)) (by @Allianaab2m)
- *(types)* InferCtx，Hidden，TyTable のフィールドをメソッドの後ろに隠す ([#930](https://github.com/emela-lang/emela/pull/930)) (by @Allianaab2m)
- *(types)* src のモジュールを層ごとにまとめる ([#929](https://github.com/emela-lang/emela/pull/929)) (by @Allianaab2m)
- *(types)* 依存の向きを揃えて check と infer の周りの循環を断つ ([#917](https://github.com/emela-lang/emela/pull/917)) (by @Allianaab2m)
- *(types)* body.rs の推論を主題ごとの子モジュールに分ける ([#915](https://github.com/emela-lang/emela/pull/915)) (by @Allianaab2m)
- *(types)* effects のテストを主題ごとに分け，handler のテストを一つのディレクトリにまとめる ([#913](https://github.com/emela-lang/emela/pull/913)) (by @Allianaab2m)
- *(core)* cover fusing a step that takes an evidence table ([#1012](https://github.com/emela-lang/emela/pull/1012)) (by @isoshigi)
- std/semaphore.emel を emela fmt で整形する ([#1041](https://github.com/emela-lang/emela/pull/1041)) (by @Allianaab2m)
- *(core)* src と tests のファイルをディレクトリにまとめる ([#916](https://github.com/emela-lang/emela/pull/916)) (by @Allianaab2m)
- *(core)* lower.rs を構文ごとのサブモジュールに分ける ([#914](https://github.com/emela-lang/emela/pull/914)) (by @Allianaab2m)
- *(core)* フィールドを外から触る箇所と opt の中のモジュールの循環をなくす ([#911](https://github.com/emela-lang/emela/pull/911)) (by @Allianaab2m)
- *(lir)* from_core のサブモジュールどうしの循環をなくす ([#920](https://github.com/emela-lang/emela/pull/920)) (by @Allianaab2m)
- *(lir)* 結合テストを analysis と opt のディレクトリに分ける ([#928](https://github.com/emela-lang/emela/pull/928)) (by @Allianaab2m)
- *(lir)* ir，heap，opt，verify の循環をなくす ([#927](https://github.com/emela-lang/emela/pull/927)) (by @Allianaab2m)
- *(lir)* フィールドを外から触る箇所をメソッドにする ([#918](https://github.com/emela-lang/emela/pull/918)) (by @Allianaab2m)
- *(wasm)* emit/mod.rs から imports，statics，bodies，lower のモジュールを分ける ([#938](https://github.com/emela-lang/emela/pull/938)) (by @Allianaab2m)
- *(wasm)* runtime を wasi，text，number のディレクトリに分け，fs.rs と float.rs を分割する ([#937](https://github.com/emela-lang/emela/pull/937)) (by @Allianaab2m)
- *(wasm)* fiber.rs をディレクトリにし，sched，line，attempt，async_bridge をその下に移す ([#936](https://github.com/emela-lang/emela/pull/936)) (by @Allianaab2m)
- *(wasm)* runtime と suspend の循環する依存を Builder の述語と共有の定数に寄せて切る ([#935](https://github.com/emela-lang/emela/pull/935)) (by @Allianaab2m)
- *(wasm)* 結合テストを values，wasi，programs，module のディレクトリに分ける ([#933](https://github.com/emela-lang/emela/pull/933)) (by @Allianaab2m)
- List の操作のコストを 3 ターゲットで確かめる ([#1023](https://github.com/emela-lang/emela/pull/1023)) (by @Allianaab2m)
- *(c)* emit.rs を builtin，value，external，entry のモジュールに分ける ([#934](https://github.com/emela-lang/emela/pull/934)) (by @Allianaab2m)
- *(fmt)* ノードの種類ごとの振り分けを printer に移し，exprs と items の循環をなくす ([#922](https://github.com/emela-lang/emela/pull/922)) (by @Allianaab2m)
- *(driver)* src のモジュールを層ごとのディレクトリにまとめ，diagnostic.rs を分ける ([#939](https://github.com/emela-lang/emela/pull/939)) (by @Allianaab2m)
- *(driver)* pipeline と frontend から型を下の層のモジュールに移し，モジュールの循環をなくす ([#932](https://github.com/emela-lang/emela/pull/932)) (by @Allianaab2m)
- *(lsp)* server のテストを機能ごとのモジュールに分ける ([#921](https://github.com/emela-lang/emela/pull/921)) (by @Allianaab2m)

## [0.29.0](https://github.com/emela-lang/emela/compare/v0.28.2...v0.29.0) - 2026-11-26

### Added

- 診断コードを 1000 ずつの帯に振り直し，同じ種類の誤りのコードをまとめる ([#905](https://github.com/emela-lang/emela/pull/905)) (by @Allianaab2m)
- Task.Group と Task.Background で並行に仕事を始められるようにする ([#849](https://github.com/emela-lang/emela/pull/849)) (by @Allianaab2m)
- [**breaking**] ビルドターゲット c を削除し，未知のターゲットにする ([#835](https://github.com/emela-lang/emela/pull/835)) (by @Allianaab2m)
- emela build の main.mjs を JS ホストで直接起動すると main を実行する ([#725](https://github.com/emela-lang/emela/pull/725)) (by @Satoru314)
- capability を型と R で区別し，Fiber.scope の本体が scope を引数で受け取る ([#813](https://github.com/emela-lang/emela/pull/813)) (by @Allianaab2m)
- *(cli)* 依存の取得と C コンパイラの実行中に進捗を出す ([#802](https://github.com/emela-lang/emela/pull/802)) (by @Allianaab2m)
- 効果の別名 x <- Effect を書ける．closure の R は呼ぶ側だけが満たす ([#791](https://github.com/emela-lang/emela/pull/791)) (by @Allianaab2m)
- Deferred・Queue・Semaphore を with の項目で作れるようにする ([#848](https://github.com/emela-lang/emela/pull/848)) (by @Allianaab2m)
- handler に型パラメータを書き，with・layer・by の項目ごとに型引数を決められるようにする ([#825](https://github.com/emela-lang/emela/pull/825)) (by @Allianaab2m)
- [**breaking**] 外部関数のホストの副作用を宣言したモジュールの External として R に入れる ([#896](https://github.com/emela-lang/emela/pull/896)) (by @Allianaab2m)
- 型引数を [C: Capability] で capability に制約できる ([#800](https://github.com/emela-lang/emela/pull/800)) (by @Allianaab2m)
- [**breaking**] 束縛した項目は名前で供給しない ([#888](https://github.com/emela-lang/emela/pull/888)) (by @Allianaab2m)
- @entry(Http.serve) の app が Spawn で仕事を始められるようにする ([#850](https://github.com/emela-lang/emela/pull/850)) (by @Allianaab2m)
- Std.Tcp で TCP に接続し，TLS に昇格できるようにする（JS） ([#845](https://github.com/emela-lang/emela/pull/845)) (by @Allianaab2m)
- suspend fn で resume の後に中断しうる呼び出しを禁止する ([#847](https://github.com/emela-lang/emela/pull/847)) (by @Allianaab2m)
- fn の型に現れない型引数に警告 W0305 を出す ([#823](https://github.com/emela-lang/emela/pull/823)) (by @Allianaab2m)
- Duration.parse で長さの文字列を読み，Duration を Encode，Decode，Shaped できるようにする ([#846](https://github.com/emela-lang/emela/pull/846)) (by @Allianaab2m)
- Instant.parse で日時の文字列を読み，Instant を Encode，Decode，Shaped できるようにする ([#801](https://github.com/emela-lang/emela/pull/801)) (by @somnicattus)
- *(lir)* normalize switches in LIR (E4) ([#775](https://github.com/emela-lang/emela/pull/775)) (by @isoshigi)
- background が閉じず、body の終了後も task を start できるようにする ([#886](https://github.com/emela-lang/emela/pull/886)) (by @Allianaab2m)
- native ターゲットの境界で Bytes を C に渡せるようにする ([#884](https://github.com/emela-lang/emela/pull/884)) (by @Allianaab2m)

### Fixed

- project の中の相対パスを Windows でも / で区切って出す ([#885](https://github.com/emela-lang/emela/pull/885)) (by @Allianaab2m)
- *(lsp)* Windows で emela lsp がドライブ文字のパスと URI を変換できず，同じ project のモジュールの import を undefined module にするのを直す ([#814](https://github.com/emela-lang/emela/pull/814)) (by @somnicattus)
- handler のフィールドの集合を，操作の本体と release の終わりで R から外す ([#887](https://github.com/emela-lang/emela/pull/887)) (by @Allianaab2m)
- *(core)* 型パラメータを持つ handler の member を開くとき，内側の handler の関数に型引数を渡す ([#901](https://github.com/emela-lang/emela/pull/901)) (by @somnicattus)
- 関数の値は R によらず evidence の表を取る ([#717](https://github.com/emela-lang/emela/pull/717)) ([#894](https://github.com/emela-lang/emela/pull/894)) (by @Allianaab2m)
- *(tcp)* 同じ接続への read と write が重なった defect の文言から fiber を外す ([#851](https://github.com/emela-lang/emela/pull/851)) (by @Allianaab2m)
- *(lir)* guard the tuple SRA plan against an out-of-range index ([#786](https://github.com/emela-lang/emela/pull/786)) (by @isoshigi)
- *(lir)* normalise switches inside failure handlers ([#785](https://github.com/emela-lang/emela/pull/785)) (by @isoshigi)
- *(fmt)* guard や if の条件の長い || chain を括弧なしで改行して失敗するのを直す ([#898](https://github.com/emela-lang/emela/pull/898)) (by @kisepichu)
- *(new)* emela new が生成する main.emel を effect alias で書く ([#890](https://github.com/emela-lang/emela/pull/890)) (by @Satoru314)
- *(pome)* Windows で Pome.lock がまだない project の emela pome install と add が os error 87 で失敗するのを直す ([#810](https://github.com/emela-lang/emela/pull/810)) (by @somnicattus)

### Other

- add the IR optimisation switch and the C runtime size classes ([#627](https://github.com/emela-lang/emela/pull/627)) (by @isoshigi)
- README の Status を 0.28.2 に合わせ，0.28 で入ったものを next から 0.28 の行に移す ([#824](https://github.com/emela-lang/emela/pull/824)) (by @Allianaab2m)
- 各クレートの統合テストを 1 つのテストバイナリにまとめる ([#796](https://github.com/emela-lang/emela/pull/796)) (by @Allianaab2m)
- *(core)* fuse an array pipeline ([#769](https://github.com/emela-lang/emela/pull/769)) (by @isoshigi)
- *(core)* fuse map and fold over a range ([#768](https://github.com/emela-lang/emela/pull/768)) (by @isoshigi)
- *(core)* fuse string concatenation ([#767](https://github.com/emela-lang/emela/pull/767)) (by @isoshigi)
- *(core)* remove the bounds checks the ranges prove ([#766](https://github.com/emela-lang/emela/pull/766)) (by @isoshigi)
- *(core)* remove common subexpressions in a let chain ([#765](https://github.com/emela-lang/emela/pull/765)) (by @isoshigi)
- *(core,lir)* check the range, borrow and ownership analyses ([#761](https://github.com/emela-lang/emela/pull/761)) (by @isoshigi)
- *(core)* count uses and build the call graph ([#758](https://github.com/emela-lang/emela/pull/758)) (by @isoshigi)
- *(core)* summarise effects and defects ([#757](https://github.com/emela-lang/emela/pull/757)) (by @isoshigi)
- *(core)* run the reduction pipeline by default ([#756](https://github.com/emela-lang/emela/pull/756)) (by @isoshigi)
- *(core)* move loop unswitching into the loop module ([#755](https://github.com/emela-lang/emela/pull/755)) (by @isoshigi)
- *(core)* expand small direct calls after monomorphisation ([#754](https://github.com/emela-lang/emela/pull/754)) (by @isoshigi)
- *(core)* reduce the boolean algebraic laws ([#753](https://github.com/emela-lang/emela/pull/753)) (by @isoshigi)
- *(core)* reduce a match on a known constructor ([#752](https://github.com/emela-lang/emela/pull/752)) (by @isoshigi)
- *(core)* drop a lambda that only forwards its arguments ([#751](https://github.com/emela-lang/emela/pull/751)) (by @isoshigi)
- *(core)* inline a lambda that is called once ([#750](https://github.com/emela-lang/emela/pull/750)) (by @isoshigi)
- *(core)* substitute let-bound copies, including inside lambdas ([#749](https://github.com/emela-lang/emela/pull/749)) (by @isoshigi)
- *(core)* register the fusion laws and test their equations ([#748](https://github.com/emela-lang/emela/pull/748)) (by @isoshigi)
- *(core)* complete the substitution engine ([#747](https://github.com/emela-lang/emela/pull/747)) (by @isoshigi)
- *(core)* fold operations on literals ([#746](https://github.com/emela-lang/emela/pull/746)) (by @isoshigi)
- *(core)* add the pass interfaces and counters ([#745](https://github.com/emela-lang/emela/pull/745)) (by @isoshigi)
- *(core,c)* inline array reads and hoist their bounds test ([#640](https://github.com/emela-lang/emela/pull/640)) (by @isoshigi)
- *(core)* build an array from a range without the list ([#638](https://github.com/emela-lang/emela/pull/638)) (by @isoshigi)
- *(core)* inline small non-recursive functions ([#635](https://github.com/emela-lang/emela/pull/635)) (by @isoshigi)
- *(core)* lower List.fold and List.map over a range to a loop ([#634](https://github.com/emela-lang/emela/pull/634)) (by @isoshigi)
- *(core)* fuse Option.or and match over Array.get ([#631](https://github.com/emela-lang/emela/pull/631)) (by @isoshigi)
- *(string)* convert ASCII case in one allocation ([#630](https://github.com/emela-lang/emela/pull/630)) (by @isoshigi)
- *(std)* update a Map in one descent ([#629](https://github.com/emela-lang/emela/pull/629)) (by @isoshigi)
- *(core)* add the Core IR optimisation pipeline and the differential harness ([#628](https://github.com/emela-lang/emela/pull/628)) (by @isoshigi)
- *(std)* std のドキュメントコメントで仕様を安定名で参照し，説明の無い公開 API に ## を書く ([#826](https://github.com/emela-lang/emela/pull/826)) (by @Allianaab2m)
- *(core)* IR の dump でローカル変数を関数ごとに 0 から数え，std の変更で関係のない snapshot が動かないようにする ([#807](https://github.com/emela-lang/emela/pull/807)) (by @somnicattus)
- *(lir)* share the reachability analysis and prune functions ([#778](https://github.com/emela-lang/emela/pull/778)) (by @isoshigi)
- *(lir)* replace a closure record with its scalar captures ([#776](https://github.com/emela-lang/emela/pull/776)) (by @isoshigi)
- *(lir)* reuse a uniquely owned record ([#774](https://github.com/emela-lang/emela/pull/774)) (by @isoshigi)
- *(lir)* remove dead pure lets and change the LIR defaults ([#773](https://github.com/emela-lang/emela/pull/773)) (by @isoshigi)
- *(lir)* specialise the drop of a block without references ([#772](https://github.com/emela-lang/emela/pull/772)) (by @isoshigi)
- *(lir)* infer borrowed parameters ([#771](https://github.com/emela-lang/emela/pull/771)) (by @isoshigi)
- *(lir)* drop the reference a borrowed view does not need ([#764](https://github.com/emela-lang/emela/pull/764)) (by @isoshigi)
- *(lir)* call a known closure directly ([#763](https://github.com/emela-lang/emela/pull/763)) (by @isoshigi)
- *(lir)* replace a non-escaping scalar record with its fields ([#762](https://github.com/emela-lang/emela/pull/762)) (by @isoshigi)
- *(lir)* analyse variable liveness ([#760](https://github.com/emela-lang/emela/pull/760)) (by @isoshigi)
- *(lir)* analyse which values escape ([#759](https://github.com/emela-lang/emela/pull/759)) (by @isoshigi)
- *(lir)* build a string of three or more pieces in one allocation ([#637](https://github.com/emela-lang/emela/pull/637)) (by @isoshigi)
- *(lir)* take back a reference that reference counting only lends ([#636](https://github.com/emela-lang/emela/pull/636)) (by @isoshigi)
- *(lir)* replace non-escaping tuples with scalars ([#633](https://github.com/emela-lang/emela/pull/633)) (by @isoshigi)
- *(lir)* split the interpolation concatenation and from_core ([#626](https://github.com/emela-lang/emela/pull/626)) (by @isoshigi)
- *(wasm)* hold records and tuples by value by default ([#782](https://github.com/emela-lang/emela/pull/782)) (by @isoshigi)
- *(wasm)* read inline array elements into value locals ([#781](https://github.com/emela-lang/emela/pull/781)) (by @isoshigi)
- *(wasm)* pass records by value and box them at escape boundaries ([#780](https://github.com/emela-lang/emela/pull/780)) (by @isoshigi)
- *(wasm)* store array elements inline ([#779](https://github.com/emela-lang/emela/pull/779)) (by @isoshigi)
- *(wasm)* hold records by value in locals ([#777](https://github.com/emela-lang/emela/pull/777)) (by @isoshigi)
- *(c)* hold records and tuples by value ([#639](https://github.com/emela-lang/emela/pull/639)) (by @isoshigi)
- *(codegen-c)* ランタイムのオブジェクトとサニタイザの確認をテストのプロセス間で使い回す ([#844](https://github.com/emela-lang/emela/pull/844)) (by @Allianaab2m)
- bytes_cross_to_c の待ち合わせを時間に頼らない形にする ([#891](https://github.com/emela-lang/emela/pull/891)) (by @Allianaab2m)
- run the record scalar replacement end to end ([#784](https://github.com/emela-lang/emela/pull/784)) (by @isoshigi)
- *(driver)* compare the optimisation of every target on the opt fixtures ([#744](https://github.com/emela-lang/emela/pull/744)) (by @isoshigi)
- insta の一時ファイル .doctor.rs.pending-snap を追跡から外し，.gitignore に足す ([#793](https://github.com/emela-lang/emela/pull/793)) (by @Allianaab2m)

## [0.28.2](https://github.com/emela-lang/emela/compare/v0.28.1...v0.28.2) - 2026-11-22

### Fixed

- *(core)* suspend handler の member を持つ effect を，型検査と同じく Immediate でないとする ([#713](https://github.com/emela-lang/emela/pull/713)) (by @somnicattus)
- *(types)* with の項目で引数のある handler member の括弧を省いたら E0434 にする ([#706](https://github.com/emela-lang/emela/pull/706)) (by @somnicattus)
- *(core)* effect のキーに capability の型の effect を入れ，State[use A] と State[use B] を別の effect にする ([#708](https://github.com/emela-lang/emela/pull/708)) (by @somnicattus)

### Other

- *(spec)* Instant.to_string の形式を一意に書き，RFC 3339 との関係を書く ([#729](https://github.com/emela-lang/emela/pull/729)) (by @somnicattus)
- *(lir)* 空の evidence の表を WASM と C で null にし，確保しない ([#721](https://github.com/emela-lang/emela/pull/721)) (by @Allianaab2m)
- Rust のテストを速くする（コーパスの分割と Bun の shard 化） ([#716](https://github.com/emela-lang/emela/pull/716)) (by @Allianaab2m)

## [0.28.1](https://github.com/emela-lang/emela/compare/v0.28.0...v0.28.1) - 2026-11-19

### Fixed

- *(cli)* emela check でも [build].target の知らないターゲットを E0232 にし，Pome.toml をプロジェクトからの相対パスで示す ([#698](https://github.com/emela-lang/emela/pull/698)) (by @Allianaab2m)
- *(types)* 同じ推論グループの参照で相手の推論した E と R に引数を当てはめ，Set.filter に解けていない変数が出ないようにする ([#697](https://github.com/emela-lang/emela/pull/697)) (by @Allianaab2m)
- *(core)* 同じ with の L by P で，P が使う基の effect を同じ with の先行ハンドラから渡す ([#695](https://github.com/emela-lang/emela/pull/695)) (by @Allianaab2m)
- *(driver)* 構文エラーがあるとき emela run と build を lowering の前で止め，コードの無いエラーを出さないようにする ([#696](https://github.com/emela-lang/emela/pull/696)) (by @Allianaab2m)
- *(playground)* emela-playground から言語サーバーを 1 通ずつ動かせるようにし，ブラウザのエディタで補完やホバーを使えるようにする ([#681](https://github.com/emela-lang/emela/pull/681)) (by @Allianaab2m)

## [0.28.0](https://github.com/emela-lang/emela/compare/v0.27.1...v0.28.0) - 2026-11-18

### Added

- ProcessHost と PageHost で host を型で区別し，with Process で process 用の handler を使う ([#668](https://github.com/emela-lang/emela/pull/668)) (by @Allianaab2m)
- capability の型 use E を書き，capability を値として渡せるようにする ([#665](https://github.com/emela-lang/emela/pull/665)) (by @Allianaab2m)
- with や Fiber.scope から capability を持ち出す値に警告を出す ([#648](https://github.com/emela-lang/emela/pull/648)) (by @Allianaab2m)
- Pome.toml の [experimental] と --experimental-<name> で実験的な機能を有効にできるようにする ([#644](https://github.com/emela-lang/emela/pull/644)) (by @Allianaab2m)
- WASM でも閉じた stdout に書くとプログラムを 141 で終える ([#588](https://github.com/emela-lang/emela/pull/588)) (by @Allianaab2m)
- ブラウザで動くコンパイラ emela-playground を足し，リリースに wasm を載せる ([#615](https://github.com/emela-lang/emela/pull/615)) (by @Allianaab2m)
- main が ExitCode を返して終了コードを選べるようにする ([#591](https://github.com/emela-lang/emela/pull/591)) (by @Allianaab2m)
- Std.Process の Stdout と Stderr で改行なしの出力を書けるようにする ([#587](https://github.com/emela-lang/emela/pull/587)) (by @Allianaab2m)
- --target native でネイティブ実行ファイルをビルドできる ([#573](https://github.com/emela-lang/emela/pull/573)) (by @Allianaab2m)
- Std.Process でプロセスの引数と標準入力を読めるようにする ([#575](https://github.com/emela-lang/emela/pull/575)) (by @Allianaab2m)
- Bun の最小バージョンを 1.4.3 にする ([#562](https://github.com/emela-lang/emela/pull/562)) (by @Allianaab2m)
- EMELA_JS_HOST で JS host を選べるようにし、Bun をサポートする ([#559](https://github.com/emela-lang/emela/pull/559)) (by @Allianaab2m)
- emela doctor で各ターゲットに必要なプログラムを確かめられるようにする ([#556](https://github.com/emela-lang/emela/pull/556)) (by @Allianaab2m)
- [**breaking**] emelinoへの分離に伴い組み込みCバックエンドを削除 ([#538](https://github.com/emela-lang/emela/pull/538)) (by @aoi-netai)
- 一つの handler で複数の効果を実装し，use A + B を少ない効果の型に渡せるようにする ([#672](https://github.com/emela-lang/emela/pull/672)) (by @Allianaab2m)
- effect に handler member を宣言し，with x = Files.Open(p) で開けるようにする ([#671](https://github.com/emela-lang/emela/pull/671)) (by @Allianaab2m)
- Encode，Decode，ObjectKey，Shaped を derive でき，Std.Dynamic，Std.Shape，Std.Json を使える ([#589](https://github.com/emela-lang/emela/pull/589)) (by @Allianaab2m)
- handler の init で Self(...) と書けるようにする ([#646](https://github.com/emela-lang/emela/pull/646)) (by @Allianaab2m)
- ブロックの中に局所関数 fn name(...) を書ける ([#574](https://github.com/emela-lang/emela/pull/574)) (by @Allianaab2m)
- Semaphore で同時に走る fiber の数を制限し，Queue で fiber の間で値を受け渡せるようにする ([#590](https://github.com/emela-lang/emela/pull/590)) (by @Allianaab2m)
- List，Array，Map，Set の each で要素ごとに f を呼べるようにする ([#581](https://github.com/emela-lang/emela/pull/581)) (by @Allianaab2m)
- derive した Encode と Decode で欠けたキーと null を Option と Presence で書き分ける ([#657](https://github.com/emela-lang/emela/pull/657)) (by @Allianaab2m)
- *(wasm)* run fibers with scopes and deferred values ([#507](https://github.com/emela-lang/emela/pull/507)) (by @Allianaab2m)
- emela を Windows（x86_64-pc-windows-msvc）向けにもビルドしてリリースする ([#578](https://github.com/emela-lang/emela/pull/578)) (by @Allianaab2m)
- JS の launcher 名（main, $start）と重なる host export を E0438 にする ([#570](https://github.com/emela-lang/emela/pull/570)) (by @Allianaab2m)
- Pome.toml の [pome].license を SPDX license expression として読む ([#542](https://github.com/emela-lang/emela/pull/542)) (by @Allianaab2m)

### Fixed

- *(types)* @entry のアダプタが予約名を 2 回 export すると E0438 が二重に出ていたのを直す ([#551](https://github.com/emela-lang/emela/pull/551)) (by @Allianaab2m)
- *(core)* 型引数に関数を持つ値を書かれた Show で補間すると lowering が拒否していたのを直す ([#549](https://github.com/emela-lang/emela/pull/549)) (by @Allianaab2m)
- *(c)* print the shortest digits for powers of two ([#608](https://github.com/emela-lang/emela/pull/608)) (by @isoshigi)
- *(codegen-c)* テストの共有オブジェクトとサニタイザの確認をプロセスごとのディレクトリで作る ([#552](https://github.com/emela-lang/emela/pull/552)) (by @Allianaab2m)
- *(test)* LSP テストの shutdown が解析の遅れで落ちないようにする ([#577](https://github.com/emela-lang/emela/pull/577)) (by @Allianaab2m)

### Other

- *(syntax)* cargo-mutants で見逃していた変更を検出できるテストを足す ([#545](https://github.com/emela-lang/emela/pull/545)) (by @Allianaab2m)
- *(resolve)* cargo-mutants で見逃していた変更を検出できるテストを足す ([#546](https://github.com/emela-lang/emela/pull/546)) (by @Allianaab2m)
- *(lir)* associate string interpolation appends to the right ([#606](https://github.com/emela-lang/emela/pull/606)) (by @isoshigi)
- *(wasm)* allocate from size-class bins in the Perceus runtime ([#605](https://github.com/emela-lang/emela/pull/605)) (by @isoshigi)
- *(wasm)* reuse a static job ring for the scheduler queue ([#604](https://github.com/emela-lang/emela/pull/604)) (by @isoshigi)
- *(wasm)* name a perform's operation only when a diagnostic needs it ([#603](https://github.com/emela-lang/emela/pull/603)) (by @isoshigi)
- *(wasm)* dispatch a resumed frame with a br_table over its state ([#602](https://github.com/emela-lang/emela/pull/602)) (by @isoshigi)
- *(wasm)* remove the suspend runtime's dead queue statics ([#601](https://github.com/emela-lang/emela/pull/601)) (by @isoshigi)
- *(wasm)* build the float decimal expansion in larger chunks ([#600](https://github.com/emela-lang/emela/pull/600)) (by @isoshigi)
- *(wasm)* inline `dup` and `tag` in the emitter ([#599](https://github.com/emela-lang/emela/pull/599)) (by @isoshigi)
- *(wasm)* dispatch a tag switch with br_table ([#598](https://github.com/emela-lang/emela/pull/598)) (by @isoshigi)
- *(wasm)* emit only the Float, Bytes, Array and Unicode runtime bodies the program reaches ([#596](https://github.com/emela-lang/emela/pull/596)) (by @isoshigi)
- *(wasm)* scan for a needle's first byte a word at a time ([#595](https://github.com/emela-lang/emela/pull/595)) (by @isoshigi)
- *(wasm)* copy string ranges with memory.copy ([#594](https://github.com/emela-lang/emela/pull/594)) (by @isoshigi)
- *(wasm)* index the environment once instead of scanning it per lookup ([#593](https://github.com/emela-lang/emela/pull/593)) (by @isoshigi)
- *(wasm)* sort the listed names with an in-place heapsort ([#592](https://github.com/emela-lang/emela/pull/592)) (by @isoshigi)

## [0.27.1](https://github.com/emela-lang/emela/compare/v0.27.0...v0.27.1) - 2026-11-12

### Fixed

- *(driver)* JS ターゲットの Node の下限を 22 に上げ，古い node を止める ([#536](https://github.com/emela-lang/emela/pull/536)) (by @Allianaab2m)
- *(cli)* --version にコミットハッシュを付ける ([#534](https://github.com/emela-lang/emela/pull/534)) (by @Allianaab2m)
- reserve the JS launcher names for host exports ([#505](https://github.com/emela-lang/emela/pull/505)) (by @Allianaab2m)
- *(lsp)* 属性名とターゲット名を補完し，コメントと文字列の中では補完しない ([#529](https://github.com/emela-lang/emela/pull/529)) (by @Allianaab2m)
- *(lsp)* external のファイル引数をリンクにする ([#532](https://github.com/emela-lang/emela/pull/532)) (by @Allianaab2m)
- *(lsp)* 節と型の位置では書ける種類の名前だけを補完する ([#530](https://github.com/emela-lang/emela/pull/530)) (by @Allianaab2m)
- *(lsp)* ディスク上のファイル変更で再検査する ([#531](https://github.com/emela-lang/emela/pull/531)) (by @Allianaab2m)

## [0.27.0](https://github.com/emela-lang/emela/compare/v0.26.1...v0.27.0) - 2026-11-07

### Added

- 効果の節を uses { R } と書けるようにする ([#518](https://github.com/emela-lang/emela/pull/518)) (by @Allianaab2m)
- 無名関数を |x| e と書ける ([#516](https://github.com/emela-lang/emela/pull/516)) (by @Allianaab2m)
- escape の arm に `_` を書いて、どの error も受けられるようにする ([#512](https://github.com/emela-lang/emela/pull/512)) (by @Allianaab2m)
- Std.Array で位置で読む固定長の列を書けるようにする ([#513](https://github.com/emela-lang/emela/pull/513)) (by @Allianaab2m)

### Fixed

- *(wasm)* trap when the heap cannot grow ([#506](https://github.com/emela-lang/emela/pull/506)) (by @Allianaab2m)
- *(wasm)* show the name of an error without Show ([#443](https://github.com/emela-lang/emela/pull/443)) (by @isoshigi)

### Other

- Move attempt and Exit to Std.Exit ([#501](https://github.com/emela-lang/emela/pull/501)) (by @Allianaab2m)
- *(std)* 同梱の core と std を x.f(a) のメソッド呼び出しで書き直す ([#477](https://github.com/emela-lang/emela/pull/477)) (by @Allianaab2m)
- update Cargo.toml dependencies

### Breaking

- `attempt` と `Exit`（`Success`，`Failure`）を `Std.Fiber` から新しい `Std.Exit` に移す．`Fiber.attempt(f)` は `Exit.attempt(f)` に，`import Std.Fiber.{Exit, Success, Failure}` は `import Std.Exit.{Exit, Success, Failure}` に書き換える．古い名前は残さない（`proposals/std-exit.md`）

## [0.26.1](https://github.com/emela-lang/emela/compare/v0.26.0...v0.26.1) - 2026-10-30

### Fixed

- *(types)* order a method call only before fns of the receiver type's module ([#480](https://github.com/emela-lang/emela/pull/480)) (by @Allianaab2m)

## [0.26.0](https://github.com/emela-lang/emela/compare/v0.25.0...v0.26.0) - 2026-10-29

### Added

- CLIから組み込みCのビルドと書き込みを利用可能にする ([#387](https://github.com/emela-lang/emela/pull/387)) (by @aoi-netai)
- Std.Bytes でバイト列を扱えるようにする ([#466](https://github.com/emela-lang/emela/pull/466)) (by @Allianaab2m)
- x.f(a) でメソッド呼び出しを書ける ([#467](https://github.com/emela-lang/emela/pull/467)) (by @Allianaab2m)
- STM32F4・ESP32-C3のボード実行基盤を追加 ([#386](https://github.com/emela-lang/emela/pull/386)) (by @aoi-netai)

### Fixed

- *(wasm)* import only the std hosts reached from the entry ([#442](https://github.com/emela-lang/emela/pull/442)) (by @isoshigi)

### Other

- 多数のプログラムを回すテストを並列にする ([#456](https://github.com/emela-lang/emela/pull/456)) (by @Allianaab2m)
- update Cargo.toml dependencies
- README と docs を 0.25 に合わせ，trait の例を足す ([#464](https://github.com/emela-lang/emela/pull/464)) (by @Allianaab2m)

## [0.25.0](https://github.com/emela-lang/emela/compare/v0.24.0...v0.25.0) - 2026-10-25

### Added

- HTTP サービスを WASM で wasi:http/service の component にする ([#439](https://github.com/emela-lang/emela/pull/439)) (by @Allianaab2m)
- emela run が起動前にコマンドを標準エラーに出す ([#426](https://github.com/emela-lang/emela/pull/426)) (by @Allianaab2m)
- emela test の出力を --reporter で pretty，plain，agent から選べる ([#424](https://github.com/emela-lang/emela/pull/424)) (by @Allianaab2m)
- host に関数を公開する export と入口アダプタを書ける ([#430](https://github.com/emela-lang/emela/pull/430)) (by @Allianaab2m)
- handler の init に引数を渡せる（with H(x: ...)） ([#398](https://github.com/emela-lang/emela/pull/398)) (by @Allianaab2m)
- @entry(Http.serve) で HTTP サービスを書ける ([#434](https://github.com/emela-lang/emela/pull/434)) (by @Allianaab2m)
- WASM のターゲットで Fiber.attempt と Std.Cause を動かす ([#433](https://github.com/emela-lang/emela/pull/433)) (by @Allianaab2m)
- テストの失敗に，失敗した assert の場所を出す ([#425](https://github.com/emela-lang/emela/pull/425)) (by @Allianaab2m)
- Flow IRから組み込み向けCを生成するbackendを追加 ([#384](https://github.com/emela-lang/emela/pull/384)) (by @aoi-netai)

### Other

- [5/10] feat(wasm): const の評価と defect の note を実装 ([#402](https://github.com/emela-lang/emela/pull/402)) (by @isoshigi)
- emela new のサブコマンド追加（#214） ([#283](https://github.com/emela-lang/emela/pull/283)) (by @Satoru314)
- 仕様を spec/ に整理し，英語にして，proposal の手順と skills を足す ([#388](https://github.com/emela-lang/emela/pull/388)) (by @Allianaab2m)
- 組み込み標準ライブラリとC接続を追加 ([#385](https://github.com/emela-lang/emela/pull/385)) (by @aoi-netai)
- [10/10] feat(wasm): Std.FileSystem を WASI 0.3 の file system で動かす ([#407](https://github.com/emela-lang/emela/pull/407)) (by @isoshigi)
- [9/10] feat(wasm): Std.Clock.sleep を WASI 0.3 の async ホストで動かす ([#406](https://github.com/emela-lang/emela/pull/406)) (by @isoshigi)
- [6/10] feat(wasm): Console/Env/Random/Clock.now を WASI 0.3 で使えるようにする ([#403](https://github.com/emela-lang/emela/pull/403)) (by @isoshigi)
- [8/10] feat(wasm): suspend fn の状態機械と継続の再開を実装 ([#405](https://github.com/emela-lang/emela/pull/405)) (by @isoshigi)
- [4/10] feat(wasm): WASI 0.3 の component を出力する ([#401](https://github.com/emela-lang/emela/pull/401)) (by @isoshigi)
- [3/10] feat(wasm): Float の表示・parse・Int 変換のランタイムを追加 ([#400](https://github.com/emela-lang/emela/pull/400)) (by @isoshigi)
- [2/10] feat(wasm): String の書記素クラスタを Unicode 17.0 の UAX #29 で実装 ([#399](https://github.com/emela-lang/emela/pull/399)) (by @isoshigi)
- [1/10] refactor(wasm): emitter と runtime を機能別モジュールへ分割 ([#376](https://github.com/emela-lang/emela/pull/376)) (by @isoshigi)
- [7/10] test(wasm): C コーパスと examples を WASM で実行する ([#404](https://github.com/emela-lang/emela/pull/404)) (by @isoshigi)

## [0.24.0](https://github.com/emela-lang/emela/compare/v0.23.0...v0.24.0) - 2026-10-20

### Added

- inspect に Show を求め，error に derive を書けるようにする ([#362](https://github.com/emela-lang/emela/pull/362)) ([#365](https://github.com/emela-lang/emela/pull/365)) (by @Allianaab2m)
- ==，大小比較，補間を Eq，Ord，Show につなぐ ([#332](https://github.com/emela-lang/emela/pull/332)) ([#359](https://github.com/emela-lang/emela/pull/359)) (by @Allianaab2m)
- impl と handler の頭をコロンで書く ([#323](https://github.com/emela-lang/emela/pull/323)) ([#344](https://github.com/emela-lang/emela/pull/344)) (by @Allianaab2m)
- 無名関数の引数にパターンを書けるようにする ([#370](https://github.com/emela-lang/emela/pull/370)) (by @Allianaab2m)
- 前の impl と handler の頭に書き換えを示す ([#324](https://github.com/emela-lang/emela/pull/324)) ([#347](https://github.com/emela-lang/emela/pull/347)) (by @Allianaab2m)
- Hash を Prelude の Trait から外す ([#334](https://github.com/emela-lang/emela/pull/334)) ([#346](https://github.com/emela-lang/emela/pull/346)) (by @Allianaab2m)
- 基本型とタプル，List，Option に Eq，Ord，Show の impl を持たせる ([#331](https://github.com/emela-lang/emela/pull/331)) ([#355](https://github.com/emela-lang/emela/pull/355)) (by @Allianaab2m)
- trait と impl を型検査する ([#328](https://github.com/emela-lang/emela/pull/328)) ([#348](https://github.com/emela-lang/emela/pull/348)) (by @Allianaab2m)
- Prelude に inspect を足し，dbg から Show の制約を外す ([#343](https://github.com/emela-lang/emela/pull/343)) (by @Allianaab2m)
- 使われない derive を W0303 で知らせる ([#335](https://github.com/emela-lang/emela/pull/335)) ([#358](https://github.com/emela-lang/emela/pull/358)) (by @Allianaab2m)
- derive Eq，Ord，Show から impl を作る ([#333](https://github.com/emela-lang/emela/pull/333)) ([#356](https://github.com/emela-lang/emela/pull/356)) (by @Allianaab2m)
- 戻り値にだけ Self がある Trait の関数で Self が決まらなければ E0333 にする ([#357](https://github.com/emela-lang/emela/pull/357)) (by @Allianaab2m)
- 単相化で impl を選ぶ ([#330](https://github.com/emela-lang/emela/pull/330)) ([#350](https://github.com/emela-lang/emela/pull/350)) (by @Allianaab2m)
- Trait.f(x) を解決し，型引数の制約を呼び出しの場所で検査する ([#329](https://github.com/emela-lang/emela/pull/329)) ([#349](https://github.com/emela-lang/emela/pull/349)) (by @Allianaab2m)
- Std.Map と Std.Set を足す ([#340](https://github.com/emela-lang/emela/pull/340)) ([#366](https://github.com/emela-lang/emela/pull/366)) (by @Allianaab2m)
- List，String，Int64 の関数を足し，List.sort を Ord で書く ([#339](https://github.com/emela-lang/emela/pull/339)) ([#363](https://github.com/emela-lang/emela/pull/363)) (by @Allianaab2m)
- std の型に derive と Show の impl を付ける ([#337](https://github.com/emela-lang/emela/pull/337)) ([#361](https://github.com/emela-lang/emela/pull/361)) (by @Allianaab2m)
- 制約を持つ型引数のある pub の fn を JS で export するとき E0327 にする ([#354](https://github.com/emela-lang/emela/pull/354)) (by @Allianaab2m)
- core と std の性質を brix で確かめる tests/laws と，Std.Test を std から外す ([#320](https://github.com/emela-lang/emela/pull/320)) (by @Allianaab2m)

### Other

- Std.Map を opaque な enum にし，平衡の処理を読みやすく書き直す ([#369](https://github.com/emela-lang/emela/pull/369)) ([#371](https://github.com/emela-lang/emela/pull/371)) (by @Allianaab2m)
- merge queue を入れ，テストを 3 台に分けて回し，docs だけの変更ではテストを飛ばす ([#345](https://github.com/emela-lang/emela/pull/345)) (by @Allianaab2m)
- *(pome)* 既定の proxy と sumdb を emela.dev のサブドメインにする ([#360](https://github.com/emela-lang/emela/pull/360)) (by @Allianaab2m)

## [0.23.0](https://github.com/emela-lang/emela/compare/v0.22.0...v0.23.0) - 2026-10-19

### Added

- impl に足りない Trait のメソッドを E0325 にする ([#317](https://github.com/emela-lang/emela/pull/317)) (by @Allianaab2m)
- テストのルート test/ と，そこからだけ使える [dev-dependencies] ([#312](https://github.com/emela-lang/emela/pull/312)) (by @Allianaab2m)
- *(pome)* テストでだけ使う依存 [dev-dependencies] と emela pome add --dev ([#311](https://github.com/emela-lang/emela/pull/311)) (by @Allianaab2m)
- *(lsp)* 診断を直す quickfix と impl のスタブ生成を足す ([#315](https://github.com/emela-lang/emela/pull/315)) (by @Allianaab2m)
- *(lsp)* hover，signatureHelp，completion に ## の doc コメントを出す ([#314](https://github.com/emela-lang/emela/pull/314)) (by @Allianaab2m)
- *(lsp)* documentHighlight，workspace/symbol，foldingRange，selectionRange，typeDefinition，implementation を足す ([#313](https://github.com/emela-lang/emela/pull/313)) (by @Allianaab2m)

### Other

- *(lsp)* quickfix のテストで初期の診断を先に読み，shutdown との競合をなくす ([#319](https://github.com/emela-lang/emela/pull/319)) (by @Allianaab2m)

## [0.22.0](https://github.com/emela-lang/emela/compare/v0.21.0...v0.22.0) - 2026-10-18

### Added

- @external が指すファイルを JS の出力先に写して相対パスで読む ([#307](https://github.com/emela-lang/emela/pull/307))
- *(pome)* emela pome add --allow-external と，lock の @external の一覧 ([#306](https://github.com/emela-lang/emela/pull/306))
- *(pome)* 依存の @external を [external] allow で許し，[pome].targets を検査する ([#301](https://github.com/emela-lang/emela/pull/301))
- *(pome)* 依存の Pome のモジュールをルート名の下に見せて build に組み込む ([#297](https://github.com/emela-lang/emela/pull/297))
- *(pome)* emela pome の add，remove，install，update，list，verify ([#287](https://github.com/emela-lang/emela/pull/287))
- Std.Test に PBT とアサーション補助を同梱する ([#281](https://github.com/emela-lang/emela/pull/281))
- *(core)* 数値ヘルパーと Bool の変換関数を追加 ([#278](https://github.com/emela-lang/emela/pull/278))
- *(pome)* github.com のリポジトリの中のディレクトリの Pome を取る ([#288](https://github.com/emela-lang/emela/pull/288))
- *(pome)* emela-pome crate（Pome の解決，取得，sumdb の検証） ([#284](https://github.com/emela-lang/emela/pull/284))

### Fixed

- ライブラリ専用プロジェクトの入口と build/run を修正 ([#266](https://github.com/emela-lang/emela/pull/266)) ([#275](https://github.com/emela-lang/emela/pull/275))
- CLI のテストが同じ名前の一時ディレクトリを共有しないようにする ([#252](https://github.com/emela-lang/emela/pull/252))
- 文字列リテラルの \t，\r，\u{...} と """ の複数行の文字列を仕様 2.4 のとおりの値にする ([#280](https://github.com/emela-lang/emela/pull/280))
- const の自己参照が無限ループする問題を修正 ([#276](https://github.com/emela-lang/emela/pull/276))
- WASM のスクラッチが静的なデータと重ならないようにする ([#257](https://github.com/emela-lang/emela/pull/257))

### Other

- clarify trailing operator line continuation ([#260](https://github.com/emela-lang/emela/pull/260)) ([#274](https://github.com/emela-lang/emela/pull/274))
- WASM の線形メモリの配置を layout にまとめる ([#258](https://github.com/emela-lang/emela/pull/258))
- reuse C runtime objects across integration tests ([#277](https://github.com/emela-lang/emela/pull/277))
- 依存のテストの [pome].emela を今のコンパイラの版にする ([#308](https://github.com/emela-lang/emela/pull/308))

## [0.21.0](https://github.com/emela-lang/emela/compare/v0.20.1...v0.21.0) - 2026-10-17

### Added

- WebAssembly ターゲット（16章）への出力と実行 ([#251](https://github.com/emela-lang/emela/pull/251))
- build，run，test に --target c を足し，cc で native の実行ファイルを作る ([#240](https://github.com/emela-lang/emela/pull/240))
- JS の経路でもジェネリクスを単相化する ([#246](https://github.com/emela-lang/emela/pull/246))
- emela doc で pub な宣言の文書を HTML と Markdown に書き出す（2.2，9.2） ([#220](https://github.com/emela-lang/emela/pull/220))
- エフェクトのラベル（effect L of E, with L by P）([#256](https://github.com/emela-lang/emela/pull/256))
- Heap IR から C11 を出す emela-codegen-c と C のランタイムを足す ([#239](https://github.com/emela-lang/emela/pull/239))
- E0412 の検査を単相化した IR で行い，操作をエフェクトの具体化ごとに見る ([#247](https://github.com/emela-lang/emela/pull/247))
- C のターゲットで SystemFileSystem を動かす ([#249](https://github.com/emela-lang/emela/pull/249))
- C のターゲットにイベントループを入れ，suspend fn の外部関数を使えるようにする ([#248](https://github.com/emela-lang/emela/pull/248))
- E0412 の検査で，呼ばれる操作の本体だけをたどる ([#242](https://github.com/emela-lang/emela/pull/242))
- WASM の経路のために Core IR を単相化するパスを足す ([#232](https://github.com/emela-lang/emela/pull/232))
- C のターゲットで suspend と fiber を動かす ([#244](https://github.com/emela-lang/emela/pull/244))
- Heap IR で suspend する関数を再開できる状態機械にする（emela_lir::state_machines） ([#243](https://github.com/emela-lang/emela/pull/243))
- Heap IR に RC（Perceus）の dup と drop を入れ，検証器で釣り合いを確かめる（emela_lir::insert_rc） ([#237](https://github.com/emela-lang/emela/pull/237))
- Heap IR で defect と protect の後始末を明示的な制御にする（emela_lir::explicit_defects） ([#236](https://github.com/emela-lang/emela/pull/236))
- Heap IR の段とクロージャ変換を足す（emela_lir::to_heap の1つ目のパス） ([#235](https://github.com/emela-lang/emela/pull/235))
- 単相化した Core IR を Flow IR に変換する（emela_lir::from_core） ([#233](https://github.com/emela-lang/emela/pull/233))
- 低い IR の前の段（Flow IR）の骨組みを emela-lir に置く ([#229](https://github.com/emela-lang/emela/pull/229))

### Fixed

- C の経路で汎用のテストを落とさず，em_task の遅い2回目の完了を検出する ([#250](https://github.com/emela-lang/emela/pull/250))
- C で実行時に空の区切りの String.split を ASCII でない文字列に使ったら defect にする ([#245](https://github.com/emela-lang/emela/pull/245))

### Other

- C のエミッタを Writer 経由にし，ドライバーの Backend を target に依らない名前にする ([#254](https://github.com/emela-lang/emela/pull/254))
- 型検査のグループごとの表を疎な表にし，check を定義数に対して線形にする ([#227](https://github.com/emela-lang/emela/pull/227))
- エフェクトの操作に型を持たせ，操作の呼び出しとハンドラを検証器で確かめる ([#231](https://github.com/emela-lang/emela/pull/231))
- IR に型引数とラムダの型を持たせ，式の型と型の検証器を足す ([#230](https://github.com/emela-lang/emela/pull/230))
- IR の型を表に登録して TypeId で持つ ([#228](https://github.com/emela-lang/emela/pull/228))
- 自己末尾呼び出しのループ化を lowering の最後で1回だけかける ([#226](https://github.com/emela-lang/emela/pull/226))
- IR の Type が関数型と能力の値と型引数を落とさないようにする ([#224](https://github.com/emela-lang/emela/pull/224))
- @external の指す先を構造で持ち，同梱ファイルの出力先を JS 側で決める ([#223](https://github.com/emela-lang/emela/pull/223))
- 組み込み関数の JS の実装名を IR の表から codegen-js へ移す ([#222](https://github.com/emela-lang/emela/pull/222))
- examples と C の出力のテストのプログラムを JS と C の両方で動かして比べる ([#241](https://github.com/emela-lang/emela/pull/241))

## [0.20.1](https://github.com/emela-lang/emela/compare/v0.20.0...v0.20.1) - 2026-10-13

### Added

- パターンの数のリテラルの前に - を書けるようにする（6.5，18.1 #17） ([#210](https://github.com/emela-lang/emela/pull/210))
- Vim の色付けを直し，emela lsp の semantic tokens で能力の値に下線を引く ([#211](https://github.com/emela-lang/emela/pull/211))

### Fixed

- どのクレートの変更でも release PR が出るよう release-plz をそろえる ([#212](https://github.com/emela-lang/emela/pull/212))

## [0.20.0](https://github.com/emela-lang/emela/compare/v0.10.0...v0.20.0) - 2026-10-13

0.20 系の作り直しの最初の正式版。0.1x とは別の言語で、互換性はない。0.1x のコンパイラは
`legacy` ブランチにある。言語仕様は `docs/spec/emela-0.20.md`。

### Added

- 純粋な部分: 関数、レコード、enum、`opaque` 型、パターンマッチ、末尾呼び出し、パイプ、
  `List` / `Option`、モジュール、`@test`、`dbg`（alpha.1）
- 型付きのエラーとエフェクト: `error`、`fail`、`escape`、`effect`、`handler`、`use`、`with`、
  `@external`、`Console`（alpha.2）
- `suspend fn`、`Async`、`Immediate`、`Clock`、`Random`、`Env`、`Instant` / `Duration`（alpha.3）
- フィールドを持つハンドラ、`init` と `release`、`layer`、`State`、`Std` 名前空間、`Platform`（alpha.4）
- ファイバー（`Std.Fiber`、`Std.Cause`、`Std.Deferred`）、`FileSystem`、`Std.Path`、`Http` クライアント（alpha.5）

### Changed

- **破壊的変更**: `match` を後置にした（`x match { ... }`）。前置の `match x { ... }` は E0142
- `const` は最初に参照したときに1回だけ評価する。名前だけの循環は E0231
- ソースのルートの外のディレクトリを `check`、`build`、`run`、`test` に渡すと E0208
- 診断とコンパイラの出力を英語にした

## [0.10.0](https://github.com/emela-lang/emela/compare/v0.9.1...v0.10.0) - 2026-07-26

### Added

- std.list を effect row 多相へ、each を追加（spec 0022 案B、PR4/4） ([#105](https://github.com/emela-lang/emela/pull/105))
- effect row の erasure と LSP 表示（spec 0022 案B、PR3/4） ([#104](https://github.com/emela-lang/emela/pull/104))
- effect row 多相の型検査（row 単一化と事後 subsumption、spec 0022 案B、PR2/4） ([#103](https://github.com/emela-lang/emela/pull/103))
- effect row 多相の構文とデータ表現（spec 0022 案B、PR1/4） ([#99](https://github.com/emela-lang/emela/pull/99))
- wasm-wasip2及びjsバックエンドにFs capabilityを追加（spec 0055） ([#102](https://github.com/emela-lang/emela/pull/102))
- LSP に impl スタブ生成の codeAction を追加（spec 0033） ([#100](https://github.com/emela-lang/emela/pull/100))
- LSP に codeAction（match アーム補充）と診断 code を追加（spec 0033） ([#98](https://github.com/emela-lang/emela/pull/98))
- LSP に textDocument/hover を追加（span→型インデックス，spec 0033） ([#97](https://github.com/emela-lang/emela/pull/97))

### Fixed

- record・enum ペイロード・トレイトメソッドでも関数値の row と throws を検査（spec 0023） ([#106](https://github.com/emela-lang/emela/pull/106))

### Added

- effect row 多相（spec 0022）: 関数が呼び出し側の effect row をそのまま通せるようになった。
  `fn map<T, U, e>(list: List<T>, f: (T) -> U uses e) -> List<U> uses e` のように、`<...>` の
  小文字要素を row パラメータとして宣言し、コールバックの `uses` 行と関数自身の行に置く。
  row は呼び出しごとに単一化され、lowering で消える（実行時の表現は変わらない）。
- `std.list` の `each` / `map` / `filter` / `fold` / `fold_map` が row 多相になった。
  `list.each(xs, show)` のように effectful なコールバックを渡すと、その effect が呼び出し元に
  伝播する（`each` は新規追加）。

### Changed

- **破壊的変更**: 小文字始まりの型パラメータはエラーになった。`<...>` の要素は先頭が大文字なら
  型パラメータ、小文字なら effect row パラメータとして解釈される（spec 0022）。
- **破壊的変更**: pure 宣言のコールバック（`f: (T) -> T`）に effectful な関数値を渡すとエラーに
  なった。従来はジェネリック関数の呼び出しで effect が静かに失われていた（健全性の修正）。
  署名を row 多相（`f: (T) -> T uses e`）にするか、パラメータの row を広げて移行する。
- **破壊的変更**: 非 throwing 宣言のコールバックに throwing な関数値を渡すとエラーになった
  （同じ穴の `throws` 側）。クロージャ内の `try` / `catch` で非 throwing 化して移行する。

### Fixed

- 関数値の `uses` 行と `throws` の検査漏れを塞いだ（spec 0023）。record リテラル・enum の
  ペイロード・トレイトメソッドの引数は型変数の束縛（`match_type`）しか通っておらず、
  effect row と `throws` が比較されていなかった。そのため pure 宣言のフィールドに
  effectful な関数を格納でき、`uses {}` の `main` からその effect を実行できてしまっていた。
  **破壊的変更**: これらの位置に、宣言より広い row を持つ関数値や throwing な関数値を
  渡すコードはエラーになる（フィールド / パラメータの宣言を広げるか、`try` / `catch` で
  閉じて移行する）。

## [0.9.1](https://github.com/emela-lang/emela/compare/v0.9.0...v0.9.1) - 2026-07-23

### Fixed

- record を対象にした impl の孤児判定を修正（spec 0020） ([#95](https://github.com/emela-lang/emela/pull/95))

## [0.9.0](https://github.com/emela-lang/emela/compare/v0.8.1...v0.9.0) - 2026-07-22

### Added

- playground の実行（Run）サポートを追加（emela-wasm / docs 用） ([#94](https://github.com/emela-lang/emela/pull/94))
- シード可能 PRNG（xorshift32）を std.random に追加（spec 0054 Part B） ([#93](https://github.com/emela-lang/emela/pull/93))
- Random effect を wasi:random にバインド（spec 0054 Part A） ([#92](https://github.com/emela-lang/emela/pull/92))
- ビット演算子 `& | ^ ~ << >> >>>` を追加（spec 0053） ([#91](https://github.com/emela-lang/emela/pull/91))
- WASI 0.2 component-model backend wasm-wasip2（spec 0052） ([#90](https://github.com/emela-lang/emela/pull/90))
- HttpServer を Socket 上の派生 effect へ（spec 0046 改訂, PR3/3） ([#88](https://github.com/emela-lang/emela/pull/88))
- Socket の wasmi ホストと wasm backend glue（spec 0050, PR2/3） ([#87](https://github.com/emela-lang/emela/pull/87))
- Socket capability と registry を追加（spec 0050, PR1/3） ([#86](https://github.com/emela-lang/emela/pull/86))
- record 型にジェネリクスを導入（spec 0028） ([#85](https://github.com/emela-lang/emela/pull/85))
- effect のコンパイル時 DI（デフォルト経路, spec 0049） ([#84](https://github.com/emela-lang/emela/pull/84))
- Bytes 型を導入（spec 0051） ([#82](https://github.com/emela-lang/emela/pull/82))

## [0.8.1](https://github.com/emela-lang/emela/compare/v0.8.0...v0.8.1) - 2026-07-21

### Fixed

- implement Eq, Show Trait for http.Method ([#80](https://github.com/emela-lang/emela/pull/80))

## [0.8.0](https://github.com/emela-lang/emela/compare/v0.7.1...v0.8.0) - 2026-07-21

### Added

- 関数値の effect subsumption (spec 0023) ([#79](https://github.com/emela-lang/emela/pull/79))
- demote Option to a Core-Prelude enum (spec 0041/0042) ([#78](https://github.com/emela-lang/emela/pull/78))
- add the lang-item attribute for role binding (spec 0039/0041) ([#77](https://github.com/emela-lang/emela/pull/77))
- capability manifest & embedder-defined capabilities (spec 0025/0026) ([#73](https://github.com/emela-lang/emela/pull/73))

### Fixed

- remove non-conformant `?`-on-Option (spec 0011/0042) ([#76](https://github.com/emela-lang/emela/pull/76))
- 改行後の行頭二項演算子を式の継続としてパース ([#62](https://github.com/emela-lang/emela/pull/62)) ([#75](https://github.com/emela-lang/emela/pull/75))

## [0.7.1](https://github.com/emela-lang/emela/compare/v0.7.0...v0.7.1) - 2026-07-20

### Fixed

- close HTTP server connections gracefully to avoid client resets ([#68](https://github.com/emela-lang/emela/pull/68))

## [0.7.0](https://github.com/emela-lang/emela/compare/v0.6.0...v0.7.0) - 2026-07-20

### Added

- ARC — deterministic reference counting for the wasm backend (spec 0048) ([#67](https://github.com/emela-lang/emela/pull/67))
- HTTP client and server (specs 0043–0046) ([#61](https://github.com/emela-lang/emela/pull/61))
- Monoid trait with return-position Self dispatch (spec 0047) ([#65](https://github.com/emela-lang/emela/pull/65))
- [**breaking**] move Char/String/Array builtins to intrinsics (spec 0021) ([#64](https://github.com/emela-lang/emela/pull/64))

## [0.6.0](https://github.com/emela-lang/emela/compare/v0.5.0...v0.6.0) - 2026-07-19

### Added

- attributes and unit testing (specs 0039/0040) ([#60](https://github.com/emela-lang/emela/pull/60))
- [**breaking**] module-unit imports and first-class effects (spec 0037) ([#57](https://github.com/emela-lang/emela/pull/57))
- adopt clap for a friendly `emela --help` (closes #17) ([#58](https://github.com/emela-lang/emela/pull/58))

## [0.5.0](https://github.com/emela-lang/emela/compare/v0.4.0...v0.5.0) - 2026-07-18

### Added

- reserve embedded std module names (spec 0038) ([#56](https://github.com/emela-lang/emela/pull/56))
- intrinsic single-declaration rule (spec 0038) ([#54](https://github.com/emela-lang/emela/pull/54))
- embed std.io/clock/string/float as compiler-resolved modules (spec 0038) ([#53](https://github.com/emela-lang/emela/pull/53))

## [0.4.0](https://github.com/emela-lang/emela/compare/v0.3.0...v0.4.0) - 2026-07-12

### Added

- string/array/sqrt primitives and multi-module fixes for stdlib ([#52](https://github.com/emela-lang/emela/pull/52))
- add effect declarations (spec 0036) ([#50](https://github.com/emela-lang/emela/pull/50))

## [0.3.0](https://github.com/emela-lang/emela/releases/tag/v0.3.0) - 2026-07-12

### Added

- implement pipeline operator `|>` (spec 0019) ([#43](https://github.com/emela-lang/emela/pull/43))

## [0.2.1](https://github.com/emela-lang/emela/releases/tag/v0.2.1) - 2026-07-12

### Fixed

- preserve non-tail block expressions during lowering ([#38](https://github.com/emela-lang/emela/pull/38))

## [0.2.0](https://github.com/emela-lang/emela/releases/tag/v0.2.0) - 2026-07-05

### Added

- qualify enum variants and conversions with `::` (spec 0018 R7)
- qualified imports and calls (spec 0018)
- language primitives for pure to_string (if, /, %, Char, ++)
- implement throws-based error handling (spec 0011)
- platform functions resolved by the backend runtime (spec 0013)
- *(backend-wasm)* compile the full IR to WebAssembly (Tier 1)
- *(codegen)* add external-process backend plugins

### Other

- v0.2.0 ([#31](https://github.com/emela-lang/emela/pull/31))
- Merge generic functions (spec 0014) into feat/new-spec
- clock platform function (JS) and browser playground scaffolding
- split into a Cargo workspace with a published codegen core

### Added
- Language server: `emela lsp` (spec 0033) speaks LSP over stdio — diagnostics
  on open/change/save covering every compiler error, and context-aware
  completion (import paths, `match`/`catch` enum variants, `uses` effect names,
  `::` type paths, keywords, in-scope functions and locals). Editor setup lives
  in `docs/lsp.md`, with a VSCode client under `editors/vscode/`.
- Multi-error reporting (spec 0033): the frontend collects errors across
  declarations instead of stopping at the first — the lexer skips bad
  characters, the parser recovers at top-level declarations, imports and the
  type checker report per item — and `emela check` prints them all.
- Comparison operators `!=`, `>`, `<=`, `>=`, desugaring to `Eq`/`Ord` (spec 0027).
- Short-circuiting logical operators `&&`, `||`, and prefix `!` (spec 0027).
- Generic `enum` declarations with type parameters, including recursive types
  such as `List<T>` (spec 0028); type arguments are inferred at construction and
  each instantiation is monomorphized.
- Cross-module type imports: an imported module's `enum`/`trait`/`impl`
  declarations travel with its functions, so a package can export a type.
- `check --library` (alias `--lib`): type-checks a module that has no `main`.
- Core Prelude instances `Eq`/`Show for Bool` and `Eq`/`Ord for String`
  (the latter backed by new `string_eq` / `string_lt` intrinsics).
- Example standard library modules: `std.list`, `std.ord`, `std.int`, and a
  `std.option` starter.
- Packaging: **Pomes** and decentralized dependency management (spec 0032).
  `emela new <name>` scaffolds an entry Pome; `emela pome add|remove|list|update|
  install|search` manages dependencies. A Pome is any Git repository identified
  by its `host/path` source path (`github:acme/util` shorthands normalize to it),
  versioned by `v`-prefixed semver git tags and pinned to a commit + content hash
  in `Pome.lock`. There is no central registry — resolution fetches straight from
  the source-path repository. `emela pome add` computes and shows the capability
  set the added Pome and its transitive dependencies require, from source (0025),
  before writing. Workspaces (`Bushel.toml`) share a single lock. Building inside
  a Pome puts each locked dependency on the import search path:
  `import <root>.<module>.<item>` resolves against the fetched source, where
  `<root>` is the dependency's source-path leaf (`github.com/acme/mathlib` →
  `mathlib`) unless the Pome overrides it with `[pome].module` (spec 0032 M2) —
  so `github.com/emela-lang/stdlib` declaring `module = "std"` is imported as
  `std.io.print` — and its modules live under `src/`.

### Changed
- Shared IR traversal and intrinsic coverage checks moved into `emela-codegen`
  so the JS and wasm backends no longer duplicate them.

<!--
Release process:
  1. Land changes on `dev` (nightly prereleases publish automatically).
  2. Promote `dev` -> `main`, move this section under a new `## [x.y.z]` heading,
     and bump `version` in the workspace Cargo.toml.
  3. Tag `main`: `git tag vX.Y.Z && git push origin vX.Y.Z` -> stable release.
-->
