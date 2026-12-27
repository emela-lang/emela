# Emela のベンチマーク

目的は順位でなく，Emela が遅くなる原因を見つけること．同じアルゴリズムを C，JS，Emela（native / js / wasm）で書き，C との比を見る．

```console
$ ./run.py                      # 全問，5回，1分ほど
$ ./run.py --rounds 3 n-body    # 1問だけ
```

結果は `results/` に JSON と Markdown で残る．計測中はほかの負荷をかけない．

main に push するたびに `.github/workflows/bench.yml` が全問を計測し，Emela の結果を [Bencher](https://bencher.dev/perf/emela-lang) に送る．
送る JSON は `./run.py --bmf bmf.json` で手元でも作れる．共有ランナーの時間はぶれるので，`vs-c`（最大サイズだけ）と `artifact-size` を先に見る．

## 揃えていること

- 全言語で同じアルゴリズム，1スレッド，手書き SIMD なし，外部ライブラリなし
- `c` は `emela build --target native` と同じ C コンパイラ，同じフラグ．`c-fast` は `-O3` と CPU 指定を付けた参考値
- 出力が C と一致しなければ計測しない
- 実行の順番は毎回混ぜ，中央値と四分位を出す
- `vs C` は，空のプログラムの時間をそれぞれ引いてから取った比

## 揃っていないこと

- Emela は値が不変なので，C と JS が書き換える所で新しい値を作る．これは言語の差として測る
- `binary-trees` の C は1ノードごとに `malloc` と `free` を呼ぶ．メモリプールを使う C より遅い
- `build s` は，Emela では標準ライブラリと runtime の compile を含む

## 問題を足す

`problems/<名前>/` に `c/main.c`，`js/main.mjs`，`emela/` を置き，`run.py` の `SIZES` に足す．サイズは最初の引数で受け取る．
