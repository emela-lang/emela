# TASK-4B：Calyx の描画速度を他のフレームワークと比べる

先に `README.md`，`HANDOFF.md`，`NOTES.md` の末尾の節「描画の効率化（仮想 DOM なし）」を読むこと．Calyx は `examples/calyx/`．

## 目的

js-framework-benchmark（https://github.com/krausest/js-framework-benchmark ，keyed）の操作で Calyx を測り，素の JS，SolidJS，Svelte，React（できれば Vue も）と同じ条件で比べる．遅いところが分かれば，原因を特定して直す．

## やること（この順に．1 つ終えるごとに `NOTES-bench.md` に書いてコミット）

1. 測る仕組みを決める（`experiments/emelx/bench-jfb/`）
   - 第 1 候補：js-framework-benchmark の本物の runner（webdriver-ts）に Calyx を 1 つのフレームワークとして足し，他のフレームワークはその repo の実装をそのまま使う．公開されている結果と並べて読める
   - runner が重すぎる，手元で動かない場合：Playwright で同じ操作を同じ手順で測る小さな runner を書き，他のフレームワークは repo の実装をそのまま使う．何が本物と違うかを書く
   - Chromium は Playwright のもの（`~/Library/Caches/ms-playwright/chromium-1169` がある）を使ってよい
2. Calyx 版を書く（`.emelx`）．keyed の規則（行は key で対応させる，DOM を使い回さない手抜きをしない）を守る
   - 操作：1000 行を作る，1000 行を差し替える，10 行ごとに書き換える，1 行を選ぶ（`danger`），2 行を入れ替える，1 行を消す，10000 行を作る，1000 行を足す，全部消す
   - 予想：「1 行を選ぶ」は，選んだ行の id を全部の行が読むので，再描画の単位が状態 1 つだと 1000 行の binding が走り直す．これがどう出るかを見る
3. 測って比べる．操作ごとに何回か測って中央値を出し，表にする．マシン，ブラウザ，load average を書く．他のセッションのビルドと重なると数字が揺れるので，load average が低いときに測る（`uptime`）
4. 遅いところを直す（できれば）
   - 原因をプロファイルで特定してから直す（Calyx の描画，Emela の JS runtime，`dom.mjs` のどれか）
   - 直した前後の数字を同じ runner で測る．`examples/calyx/` の台本の出力が変わらないこと，`cargo gc test -p emela-driver markup` が通ること
   - Emela のコンパイラや runtime を変えたくなったら，変えずに原因と案を `NOTES-bench.md` に書く

## 守ること

- `HANDOFF.md` の「決まりごと」に従う．push と PR はしない．結果を外に公開しない
- 記録は `NOTES-bench.md` に書く（`NOTES.md` は並列のセッション A と衝突するので触らない）
- 並列のセッション A（TASK-4A，Vite plugin）が `examples/calyx/calyx.emel` の host の入口（外す，HTML にする，hydration）を変えるかもしれない．こちらが変えるのは描画の内側（`draw`，`redraw`，`refresh`，`dom.mjs` の DOM 操作）に限る
- npm の依存は `bench-jfb/` の中に閉じ込め，`node_modules` や巨大な生成物をコミットしない（`.gitignore`）
- 迷う点は止まって聞かず，推す方を選んで進め，理由を残す
