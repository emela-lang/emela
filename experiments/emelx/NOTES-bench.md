# Calyx の描画速度を他のフレームワークと比べる（TASK-4B）

2026-12-17．ブランチ `experiment/emelx-4b`．指示は `TASK-4B.md`．

## 結論

- jfb の本物の runner（puppeteer）に Calyx を足して測れた．Chrome for Testing 152（headless，macOS，M3）．他は vanillajs，solid，svelte，vue，react-hooks を jfb の実装のままビルドした
- 直す前の Calyx は合計で vanillajs の 1.7〜5.7 倍．悪いのは「1 行を選ぶ」（5.7 倍）と「全部消す」（5.4 倍）
- 直した後は 1.5〜4.4 倍．全部消すは 1.5 倍，差し替えるは 3.2 → 2.1 倍（落とした region の検索の 2 乗，全 binding の購読し直し，行を 1 つずつ外す DOM 操作をやめた）
- 残る大きなもの
  - 1 行を選ぶ（4.4 倍）：状態 1 つの単位で 2000 個の binding が走り直す．予想どおり．Calyx の中では消せず，状態を分けるか field 単位で読むかの API の判断が要る（4.6）
  - 10000 行（2.6 倍）：Emela の JS runtime の fairness が描画の途中で host に返り，途中の表が paint される．`$spend` を止めると描き終わりが 400 → 218ms（4.4）
  - 作る操作の script 時間（vanillajs の 10 倍前後）：`draw` が generator で，呼び出しごとに `yield*` が挟まる（4.4）
- runtime とコンパイラは変えていない．案は 4.4 に書いた
- jfb の数字は fairness で host へ返る位置で数 ms 動く．版を比べるときは `$spend` を止めた写しでも測る（4.5）

## 1. 測る仕組み

js-framework-benchmark（以下 jfb）の本物の runner（`webdriver-ts`，puppeteer）に Calyx を 1 つのフレームワークとして足した．他のフレームワークは jfb の repo の実装をそのままビルドして使う．

| 場所 | 中身 |
|---|---|
| `bench-jfb/jfb/` | jfb の clone（`b1b9f732`，2026-12-14）．`.gitignore` でコミットしない |
| `bench-jfb/calyx/` | Calyx 版（`main.emelx`，`index.html`，jfb が読む `package.json` と `package-lock.json`） |
| `bench-jfb/build-calyx.sh` | `examples/calyx/` の `calyx.emel` と `dom.mjs` を写してビルドし，`jfb/frameworks/keyed/calyx/` に置く |
| `bench-jfb/tools/smoke.mjs` | 1 つのフレームワークで全部の操作を押して行を確かめる（runner の前に試す用） |

動かし方．

```sh
cd experiments/emelx/bench-jfb
git clone https://github.com/krausest/js-framework-benchmark.git jfb   # 一度だけ
(cd jfb/server && npm ci) && (cd jfb/webdriver-ts && npm ci --legacy-peer-deps && npm run compile)
for f in solid svelte react-hooks vue; do (cd jfb/frameworks/keyed/$f && npm ci && npm run build-prod); done
./build-calyx.sh
(cd jfb/server && npm start) &          # :8080
node tools/smoke.mjs calyx
cd jfb/webdriver-ts && npm run bench -- --headless --chromeBinary "$CHROME" --framework keyed/calyx keyed/vanillajs ...
```

- `--smoketest` で Calyx と vanillajs の全部の操作（CPU 9 つ，メモリ 3 つ，サイズ）が通った．runner は操作ごとに DOM の形（`tbody > tr` の数，`td` の中身，`danger` の行）を確かめるので，Calyx 版が jfb の規則どおりの DOM を出していることもこれで確かめた

本物と違うところ．

- ブラウザ：Chrome for Testing 152.0.7977.42（`~/.cache/puppeteer` にあったもの）．公開の結果も Chrome だが版と OS が違う（ここは macOS，Apple M3）．数字は公開の結果と並べず，同じ回の他のフレームワークとだけ比べる
- `--headless` で走らせた．公開の結果は画面ありで測っている．描画（paint）の時間が違うので，絶対値は公開の結果とずれる
- CPU の throttling（jfb が操作ごとに決めた倍率）は runner の既定のまま効かせている

決めるまでに起きたこと．

- 指示にあった Playwright の Chromium（`~/Library/Caches/ms-playwright/chromium-1169`）は使えなかった．`webdriver-ts` の `npm ci` が入れた Playwright 1.61.1 が，どの Playwright からも参照されていない古いブラウザを cache から消した（`chromium-1169`，`chromium_headless_shell-1169`，`webkit-2104` が消え，`firefox-1532`，`webkit-2311` が入った）．入れ直すには回線が約 30KB/s で遅すぎたので，puppeteer の cache の Chrome for Testing にした
- jfb の根の `npm ci` は registry の時間切れで失敗した．根の依存は lint と CLI のためで，runner とサーバーには要らない．`webdriver-ts` は依存の衝突があり `--legacy-peer-deps` が要る
- jfb のサーバーは `package-lock.json` の無いフレームワークを一覧（`/ls`）に出さない．依存の無い lock file を置いた
- `emela build` は，symlink の `dom.mjs` をプロジェクトの外のファイルとして絶対パスで import し，出力に写さない．`build-calyx.sh` は `calyx.emel` と `dom.mjs` を写してからビルドする（写しは `.gitignore`）

## 2. Calyx 版（`bench-jfb/calyx/main.emelx`）

- 状態は `Bench(ids, labels, selected, next, seed)`．行の並びは `ids: List[Int]`，ラベルは `labels: Map[Int, String]`
  - `<each>` の `render` は key ごとに 1 回，最初に渡された item で走る．後から変わるもの（ラベル，選ばれているか）は行の中で状態から読むしかない．行の id から引くので，ラベルを `Map` に分けた（`List` から探すと行ごとに行数ぶんかかる）
- 行は `<tr class={選ばれていれば "danger"}>` と，`#{label_of(s.get(), id)}` を持つ `<a>`，消す `<a>`．行は key（id）で照合し，DOM は使い回さない
- ラベルの乱数は jfb の単語の表から，状態に持つ seed の線形合同法で選ぶ（`Math.random` を使わない．ラベルの分布の違いは描画の量に効かない）
- `tr`，`td`，`a`，`table`，`tbody`，`id` を持つ `button` は Calyx に無いので，`main.emelx` の中で `Calyx.Element` から作った

### `<each>` を箱なしにした（`calyx.emel`，`dom.mjs`）

前の `<each>` は `calyx-each` の箱の中に，行ごとの `calyx-row` の箱を並べていた．`<tbody>` の中では `tbody > tr` にならず，jfb の規則（と runner の検査）に合わない．行を親へ直接置くように変えた．

- 一覧の終わりに空のテキストノードを置き，行はその前に並べる
- 行は fragment に描き，できた節点を `Row.nodes`（`Array[DomNode]`）に持つ．並べ直しは host の `place(end, old, now)` が 1 回でする．old の位置が増える最長の列（LIS）に入る節点は動かさず，残りだけを `insertBefore` する．2 行の入れ替えは 2 回の移動で済む（前は 1000 行を外して付け直していた）．消えた行の節点もここで外す
- 行の節点が後で変わりうるとき（行の thunk が状態を読む，行が fragment や一覧）は，前と同じく `calyx-row` の箱に入れる．箱なしで描くのは，状態を読まない `Element`，`Text`，部品だけ
- Dom effect に `fragment`，`nodes`，`place` を足し，`clear` で箱を空にする並べ直しをやめた．`stats` に `removed` を足した
- 台本（`emela run main.emelx`）の出力は前と同じ（117 行を diff）．`cargo gc test -p emela-driver markup` は通る
- `tools/smoke.mjs calyx` の 12 項目と，runner の `--smoketest`（DOM の形を確かめる）が通る

`emela fmt` を `calyx.emel` にかけた（前から整形されていない行が 2 つあった）．

## 3. 測った結果（直す前）

- マシン：Apple M3（8 コア），16GB，macOS．Chrome for Testing 152.0.7977.42，headless
- CPU の 9 つは 10 回ずつ（`./run-bench.sh 10`），メモリの 3 つは 3 回ずつ．中央値．jfb の決まりで 03，04，05，09 は CPU を 4 倍，06 は 2 倍遅くして測る
- load average：始めたとき 3.99（1 分値）．途中で機械がスリープし，メモリの 3 つが全フレームワークで時間切れになった．Calyx の 07 も trace の読み出しが時間切れになった．この 2 つは起きた後（load 2.8〜3.4）に取り直した
- `calyx-base` は項目 2 を終えた時点のビルド．項目 4 の前後を同じ回で比べるために名前を分けた（`./build-calyx.sh calyx-base`）
- 表は `results/base.md`，生の結果は `results/raw/`（コミットしない）

合計（クリックから描き終わるまで，ms）．括弧は vanillajs との比．

| | vanillajs | solid | svelte | vue | react-hooks | Calyx |
|---|---:|---:|---:|---:|---:|---:|
| 01 1000 行を作る | 22.6 | 24.1 (1.1) | 24.1 (1.1) | 27.4 (1.2) | 28.3 (1.2) | 48.6 (2.1) |
| 02 1000 行を差し替える | 25.1 | 28.1 (1.1) | 29.5 (1.2) | 30.5 (1.2) | 34.1 (1.4) | 85.5 (3.4) |
| 03 10 行ごとに書き換える | 14.3 | 14.7 (1.0) | 15.4 (1.1) | 17.8 (1.2) | 18.5 (1.3) | 27.4 (1.9) |
| 04 1 行を選ぶ | 3.7 | 5.3 (1.4) | 6.8 (1.9) | 5.4 (1.5) | 7.0 (1.9) | 21.6 (5.9) |
| 05 2 行を入れ替える | 15.9 | 19.0 (1.2) | 20.9 (1.3) | 18.5 (1.2) | 112.0 (7.0) | 34.1 (2.1) |
| 06 1 行を消す | 11.9 | 12.9 (1.1) | 14.1 (1.2) | 15.0 (1.3) | 14.9 (1.3) | 21.4 (1.8) |
| 07 10000 行を作る | 235.5 | 255.1 (1.1) | 262.0 (1.1) | 290.9 (1.2) | 399.9 (1.7) | 674.5 (2.9) |
| 08 1000 行を足す | 25.3 | 25.9 (1.0) | 26.9 (1.1) | 28.4 (1.1) | 30.4 (1.2) | 69.5 (2.8) |
| 09 全部消す | 9.5 | 12.7 (1.3) | 10.6 (1.1) | 14.1 (1.5) | 17.7 (1.9) | 47.8 (5.0) |

script（JS の時間，ms）．

| | vanillajs | solid | svelte | vue | react-hooks | Calyx |
|---|---:|---:|---:|---:|---:|---:|
| 01 | 1.8 | 2.7 | 3.1 | 5.6 | 6.4 | 26.0 |
| 02 | 3.8 | 5.9 | 6.6 | 8.3 | 12.6 | 58.0 |
| 03 | 0.6 | 0.9 | 1.4 | 2.5 | 4.0 | 11.7 |
| 04 | 0.4 | 1.1 | 3.0 | 1.6 | 3.3 | 16.3 |
| 05 | 0.1 | 1.3 | 1.8 | 1.7 | 20.3 | 14.8 |
| 06 | 0.4 | 0.4 | 0.6 | 2.8 | 1.4 | 7.5 |
| 07 | 17.1 | 25.1 | 27.6 | 47.1 | 153.3 | -（取り直しは合計だけ見た） |
| 08 | 1.8 | 3.0 | 3.1 | 5.2 | 6.9 | 31.4 |
| 09 | 7.3 | 10.4 | 8.5 | 11.7 | 15.6 | 45.3 |

メモリ（MB）．

| | vanillajs | solid | svelte | vue | react-hooks | Calyx |
|---|---:|---:|---:|---:|---:|---:|
| 21 読み込んだ後 | 0.6 | 0.6 | 0.7 | 0.9 | 1.2 | 1.2 |
| 22 1000 行の後 | 1.9 | 2.6 | 2.9 | 3.9 | 4.4 | 3.8 |
| 25 作って消した後 | 0.6 | 0.8 | 1.0 | 1.2 | 2.0 | 2.5 |

読み方．

- 合計では vanillajs の 1.8〜5.9 倍．script では 10〜40 倍で，描画（layout，paint）が同じ量なので合計の差が縮んで見える
- 予想どおり「1 行を選ぶ」が一番悪い（5.9 倍，script は 40 倍）．`selected` を書くと，状態を読む全部の行の binding（`class` と label，2000 個）が走り直す．値は同じなので DOM には 2 か所しか書かないが，走り直す費用が残る．03，05，06 も同じ費用を払っている（どの書き込みも同じ状態 1 つ）
- 「全部消す」（5.0 倍）と「差し替える」（3.4 倍）が次に悪い．プロファイルでは `inside`（binding が落とした region の中かを `List` で探す）が上位にいる．落とした region が 1000 個あると，binding ごとに 1000 個をなめる
- 作る方（01，07，08）は 2〜3 倍．`draw` が generator で，呼ぶたびに `$spend` と `yield*` が挟まる（Emela の JS runtime の作り）
- 25（作って消した後）が 2.5MB と大きい．消した後に何かが残っている

## 4. 遅いところを直す

前後は `tools/profile.mjs`（CPU プロファイル，throttling なし）で確かめ，最後に runner で `calyx-base` と並べて測る．`REPEAT=30` は同じ操作を 30 回して 1 回あたりにした値．busy はプロファイルのうち idle でない時間（JS，layout，paint，待つための polling を含む）．

### 4.1 落とした region の検索を `Map` にする

- `redraw` は binding ごとに「落とした region の中か」（`inside`）を調べる．落とした region を `List[Int]` で持ち，binding ごとになめていた．1000 行を消すと 2000 個の binding × 1000 個になる
- `Drawn.dropped` を `Map[Int, ()]` にした．`mounted` の見えている子の検索も同じ形（子の数の 2 乗）だったので `Map` で引く
- clear（1000 行）：17.8ms → 11.6ms（busy，1 回）．replace：88.1ms → 75.0ms

### 4.2 書き込みのたびに全部の binding を購読し直さない

- select のプロファイルでは，5.4ms のうち 1.8ms が `subscribe_reads` だった．書き込みのたびに全部の binding の読んだ名前を host に渡していた（host は重複を捨てるが，2000 回の effect の呼び出しは残る）
- `Drawn.fresh` に，足した binding と，走り直して読んだ名前が変わった binding の名前だけを集め，それだけを（名前ごとに 1 回）購読する
- 30 回の平均（busy）：select 4.7 → 3.0ms，update 23.7 → 18.1ms，swap 10.0 → 8.8ms，remove 12.3 → 11.1ms
- 台本の出力は前と同じ．`tools/smoke.mjs calyx` は 12 項目とも通る

### 4.3 行を出し入れする DOM 操作をまとめる（`dom.mjs`）

- `place`：古い行が 1 つも残らず，親に一覧の節点しか無いときは，親を `textContent = ""` で一度に空にする（前は 1000 個を 1 つずつ `remove`）．続けて入る節点は fragment にまとめて 1 回で入れる
- クリックは document に 1 つだけ listener を置き，`click` が通った要素のうち listen された要素すべてに，内側から順に届ける（前と同じ順）．要素ごとの `addEventListener` と closure をやめた．Node.js の小さな DOM は前のまま（`data-click`）
- `place_rows` は，古い行か新しい items のどちらかが空なら，古い行を key で引く `Map` を作らない
- 10 回の平均（busy，`calyx-base` → 4.1〜4.3 の後）：run（1000 行を作り直す）76.2 → 52.2ms，add 158.9 → 112.8ms．ただし replace は 4.2 の後で 54.1ms，4.3 の後で 54.5ms で，4.3 だけの差はばらつきに埋もれた．`place` の中の時間は 3.9 → 3.7ms で，`listen`（1.4ms）は上位から消えた．clear（1 回）は 4.1 の後の 11.6ms から 9〜12ms（これもばらつきの中）
- 台本の出力は前と同じ．smoke は 12 項目とも通る

### 4.4 10000 行が遅い原因は runtime の fairness（直さずに記録）

- Emela の JS runtime は，suspend する呼び出し 1000 回ごとに fiber を譲り（`$spend`，`$pause`），16 回に 1 回は host の event loop（ブラウザでは `setTimeout(0)`）を通す（`[task.basic]` の fairness，`runtime.mjs` の `$BUDGET`，`$HOST_EVERY`）．Calyx の `draw` は，部品の closure が suspend しうるので generator になり，`draw` の中の呼び出しがみな予算を使う
- 10000 行を描く間に host へ何度も返るので，ブラウザがその間に途中の表を layout，paint する．jfb は最後の paint までを測るので，その分が合計に乗る
- 確かめ方：ビルドした `emela_runtime.mjs` の写しだけ `$spend` を常に false にした版（`jfb/frameworks/keyed/calyx-nofair`，コミットしない）と比べた．runlots は busy が同じ（約 480〜510ms）のまま，描き終わりが 396〜406ms → 218〜219ms になった．1000 行（run，replace，add）は差が無い（host に返るほど yield しない）
- コンパイラと runtime は変えていない．案
  - host へ返る間隔を回数でなく時間で決める（例えば続けて 50ms 走ったら返す）．回数で決めているのは，走るたびに順番を同じにするため（`[task.basic]`）なので，時間で決めると順番の決定性と引き換えになる．host へ返る時点だけを時間で決め，fiber どうしの順番は回数のままにすれば，Emela の中の順番は変わらない
  - ブラウザでは host へ返す手段を `setTimeout(0)` でなく `MessageChannel` にする（4ms への切り上げを避ける）．ただし paint の機会を与える点は同じなので，上の案ほどは効かない
  - 描画のように「途中で譲らない」区間を書ける仕組み．言語の変更になる
- generator そのものの費用（`yield*` と `$maybe` が呼び出しごとに挟まる）も 1000 行の作成の script 時間の多くを占める．`draw` が generator なのは R に suspend する effect が入りうるため．R が suspend しない呼び出しだけを generator でない版に分ける（単相化のときに suspend するかで版を分ける）のはコンパイラの仕事なので，ここでは触らない

### 4.5 直した後の数字（runner）

`./run-bench.sh 10 vanillajs calyx-base calyx`（`results/after.md`）．load average は始めに 3.9，終わりに 1.6．

| | vanillajs | 直す前 | 直した後 |
|---|---:|---:|---:|
| 01 1000 行を作る | 22.6 | 48.3 (2.1) | 50.0 (2.2) |
| 02 1000 行を差し替える | 25.5 | 82.0 (3.2) | 53.0 (2.1) |
| 03 10 行ごとに書き換える | 13.4 | 27.1 (2.0) | 23.2 (1.7) |
| 04 1 行を選ぶ | 3.7 | 21.1 (5.7) | 16.4 (4.4) |
| 05 2 行を入れ替える | 15.9 | 34.9 (2.2) | 36.2 (2.3) |
| 06 1 行を消す | 12.9 | 21.6 (1.7) | 23.6 (1.8) |
| 07 10000 行を作る | 248.9 | 690.7 (2.8) | 652.0 (2.6) |
| 08 1000 行を足す | 27.9 | 74.2 (2.7) | 61.8 (2.2) |
| 09 全部消す | 10.2 | 55.4 (5.4) | 15.8 (1.5) |

合計（ms）の中央値．括弧は vanillajs との比．メモリは 25（作って消した後）が 2.5 → 2.2MB，他は同じ．

- 全部消す（5.4 → 1.5 倍）と差し替える（3.2 → 2.1 倍）が一番効いた（4.1 と 4.3）
- 1 行を選ぶは 5.7 → 4.4 倍．2000 個の binding が走り直すこと自体は残っている（4.6）
- 05 と 06 は script が 15.0 → 18.1ms，7.5 → 9.6ms と悪く出た．10 回とも同じ向きなので，ばらつきではない

05 と 06 が悪く出た理由を切り分けた．

- 4.2 の時点の版（`calyx-42`）を足して runner で測ると，悪くなったのは 4.1〜4.2 の時点（swap の script 22.8ms）で，4.3 で少し戻した（18.4ms）
- ところがプロファイル（CPU 4 倍遅く，10 回）では，swap の JS は直す前 23.0ms，4.2 の時点 18.6ms で，減っている
- 3 つの版の `$spend` を止めた写し（`*-nofair`）で runner を回すと，直す前が一番遅くなった

| `$spend` なし（6 回の中央値，script） | 直す前 | 4.2 の時点 | 直した後 |
|---|---:|---:|---:|
| 04 1 行を選ぶ | 21.6 | 12.8 | 12.9 |
| 05 2 行を入れ替える | 23.7 | 20.1 | 18.8 |
| 06 1 行を消す | 12.6 | 9.6 | 9.4 |

- つまり直す前の版が速く見えたのは，fairness で host へ返った位置で paint が入り，その後の仕事（全部の binding の購読し直しなど）が，jfb が測る窓（クリックから最後の paint まで）の外に出ていたため．仕事を減らすと host へ返る位置がずれ，DOM を変える前に返るようになって，逆に窓が延びた
- Calyx を jfb で測るときは，runtime の fairness の位置で数字が数 ms 動く．版を比べるときは `*-nofair` の写しでも測って，両方を見る

### 4.6 1 行を選ぶ（残っている）

- `selected` を書くと，状態を丸ごと読む 2000 個の binding（行の `class` と label）がすべて走り直す．DOM に書くのは 2 か所だけ（4.x の前から，値が同じなら書かない）．残りは binding を走らせる費用で，プロファイルでは 1 回あたり約 3ms（throttling なし）
- Calyx の中だけでは消せない．binding を走らせないと値が変わったかが分からないため．候補（どれも API か言語に触るので，実装していない）
  - 部品の状態を分ける：`selected` を別の `State` にすれば，label の binding は走らない．今の Calyx は部品 1 つに状態 1 つ（`component(init, body)`）なので，2 つ目の状態を持てる形が要る
  - 読んだ field を区別する：`Watched` が `get` でなく field の読み出しを報告できれば，`selected` を書いても `labels` を読んだ binding は起きない．`State` の上では表せない（`get` は丸ごと返す）
  - 「選ばれているか」を key ごとに配る仕組み（`selected == id` の結果が変わった 2 行だけを起こす）．値ごとに購読先を分ける API になる

## 5. task を持たない部品（Calyx loop，`examples/calyx-loop/`）

2026-12-19．部品 1 つに約 13.8KB かかる原因が「部品 = 寝ている task」だったので，部品をただの値にした版を別に書いた．言語とコンパイラは変えていない．

### 作り

- 状態はアプリに 1 つ（`Loop.run(init, view)` の `State.run`）．event を待つ task も 1 つ．クリックの処理だけが，動いている間 task になる
- 部品は markup を返すただの fn．`part(take, put, body)` が，外側の `State[S]` の一部を `State[T]` として見せる（handler `Focus`）．読み書きは今までどおり `m <- State[Model]`
- 一覧の行は `Item[A]` で今の item を読む．読むだけで，変更は元の状態を通す．`render` が最初の item を持ち続ける罠は無くなった
- markup の closure は `uses { State[T], R }` を残したまま値として持ち，走らせるたびに窓を被せる．`with` の外へ出ても `[effect.escape]` に触れない
- 書き込みの後は木を上から下りる．窓の値が前と同じで，中に外側の窓を読む binding が無ければ，中ごと飛ばす．値の比較は `==`（同じ object ならすぐ終わる）．購読の表は無い

### メモリ（Node.js，`node --expose-gc`，行ごとに状態を持つ一覧）

| | 1 行あたり（行の節点などすべて込み） | 測った範囲 |
|---|---:|---|
| Calyx，部品の行 | 約 16KB | 100 → 500 行 |
| Calyx，ただの markup の行 | 約 3.8KB | 100 → 500 行 |
| Calyx loop | 約 2.7KB | 500 → 5000 行 |

- 今の Calyx の部品の上乗せ 13.8KB の主な中身：止まっている generator 11 個とそのレジスタ（約 3.5KB），V8 の shape と prototype の情報（約 2.2KB），`AbortController` など（約 0.9KB），mailbox と購読の `Set` と `Map`（約 1KB）

### 速さ（runner，10 回の中央値，`results/loop.md`）

| 合計 ms（vanillajs との比） | Calyx | Calyx loop | solid |
|---|---:|---:|---:|
| 01 1000 行を作る | 47.4 (2.1) | 53.6 (2.4) | 23.6 (1.0) |
| 02 差し替える | 51.0 (2.0) | 50.5 (2.0) | 27.0 (1.1) |
| 03 10 行ごとに書き換える | 22.6 (1.6) | 20.6 (1.5) | 14.6 (1.0) |
| 04 1 行を選ぶ | 16.4 (3.7) | 11.6 (2.6) | 4.8 (1.1) |
| 05 入れ替える | 37.5 | 28.7 | 16.8 |
| 06 1 行を消す | 26.4 (1.9) | 23.2 (1.7) | 14.4 (1.1) |
| 07 10000 行を作る | 650.7 (2.6) | 631.6 (2.5) | 268.8 (1.1) |
| 08 1000 行を足す | 57.5 (2.2) | 65.7 (2.5) | 27.1 (1.0) |
| 09 全部消す | 14.8 (1.5) | 10.9 (1.1) | 11.6 (1.2) |

- script は 9 つとも減った（04 は 11.3 → 7.2ms，05 は 18.3 → 11.6ms）
- 01 と 08 は合計が増えた．1 回ごとの値が約 8ms 離れた 2 つの山に分かれていて，どちらの frame に乗るかで決まっている．01 の script と paint の和は 45.2 → 41.9ms で減っている
- 作る操作はほとんど変わらない．`draw` が generator であることと，10000 行で fairness が途中の表を paint させること（4.4）は同じ
- 05 の vanillajs は runner のページが閉じて測れなかったので，比を出していない
- jfb のメモリはほぼ同じ（22 は 3.7 → 3.6MB）．jfb の Calyx 版は行を部品にしていないため，上乗せがもともと無い．これは 1 回だけの値

### 確かめたこと（`examples/calyx-loop/main.emelx`）

- 窓を 2 つ並べた counter，行から外側の `State[Page]` を読む一覧，入力，並べ替え，`<show>`，行の出入り
- 処理が `sleep` している間に同じ状態へ別の書き込みが入っても，両方残る
- `tools/smoke.mjs calyx-loop` は 12 項目とも通る．台本は目で見ただけで，テストにはしていない

### 残っていること

- 部品だけの状態（打ちかけの文字，開閉）も親の型に書く．例の `Todos.draft` がそれ
- 窓にする型すべてに `derive Eq` が要る
- 外側の窓を読む binding は，どの書き込みでも走り直す（外側の値のどこを読んだかは分からない）．一覧なら，要るものを `items` で行の値に入れれば避けられる（jfb の `Line(entry, selected)`）
- クリックの処理は，部品が消えても中断されない．行の処理の中の `Item.get` は，クリックした時の item を返す
- `<spawn>` と `closable` は無い．部品の寿命に合わせて task を止める仕組みを足す必要がある
- 状態を読む子の木を作り直すこと，event を同期で扱えないことは，今の Calyx と同じ

気付いたこと：構文エラーのあるファイルで型検査が panic した（`a tuple has at least two elements`，`emela-types/src/ty.rs:394`）．予約語の `as` を `([a, ..as], ..)` と書いたとき，回復した 1 要素の tuple パターンが型検査まで届く．直していない．
