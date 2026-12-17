# Calyx の描画速度を他のフレームワークと比べる（TASK-4B）

2026-12-17．ブランチ `experiment/emelx-4b`．指示は `TASK-4B.md`．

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
