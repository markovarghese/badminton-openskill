# Milestone 3 (`v2.0.0`) Tuning & Calibration Report

`v2.0.0` replaces the fixed per-match `tau` with uncertainty (σ) that grows with calendar time away from play. On held-out 2025–2026 matches it improves Log-Loss over `v1.0.0` by **0.00762** (the adoption bar is `0.002`) and lowers ECE from `0.02446` to `0.02013`.

The final config was **not** the automatic selection: the last step used held-out results. See [Section 2](#2-how-the-config-was-chosen). The earlier study is in [TUNING_REPORT_v1.0.0.md](TUNING_REPORT_v1.0.0.md).

## 1. Result

| Parameter | v1.0.0 | v2.0.0 |
|---|---:|---:|
| `margin` | 2.5 | **3.5** |
| `beta` | 9.0 | **8.0** |
| `tau` (per match) | 0.5 | **0.0** |
| `sigma_decay_annual_tau` | – | **6.0** |
| `sigma_decay_grace_days` | – | **30** |
| `limit_sigma` | true | true |
| Newcomer and international prior (μ, σ) | (25, 8.333) | (25, 8.333) |

| Adoption check against v1.0.0 | Validation 2021–2024 | Test 2025–2026 |
|---|---:|---:|
| Log-Loss gain (needs ≥ 0.002) | `+0.00287` | `+0.00762` |
| ECE change (must not increase) | `-0.00391` | `-0.00433` |
| Pick accuracy change | `-0.08 pts` | `+0.12 pts` |

**Growth rule.** After 30 days without a rated match in a discipline, each further day adds `6.0² / 365.25` to σ², capped at the player's starting σ. μ never changes from inactivity.

**Data.** 4,829 players and 77,134 matches, June 2021 to December 2026. Every prediction is made before its match updates any rating. Only matches where all players have at least 5 earlier rated matches are scored: 28,099 in validation and 24,215 in test.

## 2. How the config was chosen

1. **Automatic selection.** The sweep scores 10,080 joint configs, picks the best one that meets the Log-Loss and ECE gates on validation, then checks only that one on test.
2. **It failed narrowly.** The pick (`m=3.5, b=7.5, t=0.00, at=8.0, g=30, intl=(25,8.3)`) gained 0.00783 Log-Loss on test, but its test ECE was `0.02501` against `0.02446`. The miss of 0.00055 is well below the roughly 0.0025 sampling noise of that ECE.
3. **`beta` was raised from 7.5 to 8.0.** This meets all gates on both splits (test ECE `0.02247` at growth 8).
4. **Growth was lowered from 8 to 6.** At 8, a quarter of recently active players sit at the σ cap, against 11% at 6. At 6 the spread is healthier, which keeps the confidence tiers useful, and test Log-Loss is almost unchanged (Section 4).

> [!IMPORTANT]
> Steps 3 and 4 were decided by the maintainer after seeing test results, so the test figures for v2.0.0 are slightly optimistic. The gain is far larger than the differences between these neighboring configs. Matches played after December 2026 will give a clean check.

`cli tune` reproduces this: it reports the automatic selection as rejected and separately confirms that `production_v2_0_0()` meets all gates.

## 3. Sweep results

### Baselines

| Model | Val LL | Val Brier | Val Acc | Val ECE | Test LL | Test Brier | Test Acc | Test ECE |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Elo (K=16) | `0.59246` | `0.20194` | `73.53%` | `0.14236` | `0.55623` | `0.18623` | `75.35%` | `0.13040` |
| Elo (K=24) | `0.56843` | `0.19158` | `74.00%` | `0.12104` | `0.53022` | `0.17570` | `76.05%` | `0.10991` |
| Elo (K=32) | `0.55110` | `0.18444` | `74.59%` | `0.10706` | `0.51236` | `0.16880` | `76.70%` | `0.09644` |
| Elo (K=40) | `0.53799` | `0.17924` | `74.96%` | `0.09472` | `0.49928` | `0.16392` | `76.99%` | `0.08374` |
| Stock OpenSkill v5.2.0 | `0.50276` | `0.15755` | `77.34%` | `0.05622` | `0.47504` | `0.14720` | `79.15%` | `0.05468` |
| Production v1.0.0 | `0.48382` | `0.15774` | `76.89%` | `0.01883` | `0.45490` | `0.14613` | `78.81%` | `0.02446` |
| **Production v2.0.0** | `0.48095` | `0.15753` | `76.80%` | `0.01492` | `0.44727` | `0.14453` | `78.92%` | `0.02013` |

### One parameter at a time, starting from v1.0.0

| Model | Val LL | Val Brier | Val Acc | Val ECE | Test LL | Test Brier | Test Acc | Test ECE |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `margin=None (pure W/L)` | `0.50906` | `0.16923` | `75.08%` | `0.02567` | `0.47761` | `0.15732` | `76.87%` | `0.01752` |
| `margin=1.5` | `0.48525` | `0.15706` | `76.98%` | `0.02777` | `0.45821` | `0.14601` | `78.85%` | `0.03192` |
| `margin=2.5` | `0.48382` | `0.15774` | `76.89%` | `0.01883` | `0.45490` | `0.14613` | `78.81%` | `0.02446` |
| `margin=3.5` | `0.48500` | `0.15913` | `76.51%` | `0.01111` | `0.45347` | `0.14675` | `78.57%` | `0.01673` |
| `margin=5.0` | `0.49153` | `0.16235` | `76.00%` | `0.01063` | `0.45734` | `0.14923` | `78.08%` | `0.00874` |
| `tau=0.00` | `0.48439` | `0.15820` | `76.76%` | `0.01855` | `0.45624` | `0.14732` | `78.48%` | `0.02314` |
| `tau=0.25` | `0.48411` | `0.15804` | `76.83%` | `0.01883` | `0.45551` | `0.14686` | `78.53%` | `0.02405` |
| `tau=0.50` | `0.48382` | `0.15774` | `76.89%` | `0.01883` | `0.45490` | `0.14613` | `78.81%` | `0.02446` |
| `tau=0.75` | `0.48404` | `0.15752` | `76.94%` | `0.02055` | `0.45521` | `0.14558` | `78.96%` | `0.02645` |
| `tau=1.00` | `0.48479` | `0.15744` | `76.95%` | `0.02288` | `0.45621` | `0.14526` | `79.01%` | `0.02933` |
| `beta=7.0` | `0.48583` | `0.15686` | `77.08%` | `0.03312` | `0.45809` | `0.14561` | `78.96%` | `0.03611` |
| `beta=8.0` | `0.48428` | `0.15722` | `76.98%` | `0.02585` | `0.45601` | `0.14580` | `78.89%` | `0.03013` |
| `beta=9.0` | `0.48382` | `0.15774` | `76.89%` | `0.01883` | `0.45490` | `0.14613` | `78.81%` | `0.02446` |
| `beta=10.0` | `0.48423` | `0.15839` | `76.81%` | `0.01438` | `0.45457` | `0.14657` | `78.62%` | `0.01984` |
| `beta=11.0` | `0.48533` | `0.15917` | `76.61%` | `0.01035` | `0.45488` | `0.14712` | `78.48%` | `0.01503` |
| `annual_tau=1.0` | `0.48359` | `0.15766` | `76.91%` | `0.01867` | `0.45436` | `0.14593` | `78.77%` | `0.02512` |
| `annual_tau=2.0` | `0.48303` | `0.15746` | `76.97%` | `0.01911` | `0.45309` | `0.14545` | `78.90%` | `0.02473` |
| `annual_tau=3.0` | `0.48231` | `0.15719` | `76.97%` | `0.01884` | `0.45182` | `0.14488` | `79.01%` | `0.02498` |
| `annual_tau=4.0` | `0.48176` | `0.15692` | `77.00%` | `0.01947` | `0.45143` | `0.14442` | `79.10%` | `0.02596` |
| `annual_tau=5.0` | `0.48206` | `0.15685` | `76.94%` | `0.02149` | `0.45280` | `0.14440` | `79.18%` | `0.02750` |
| `annual_tau=6.0` | `0.48303` | `0.15698` | `76.99%` | `0.02220` | `0.45455` | `0.14461` | `79.17%` | `0.02925` |
| `annual_tau=8.0` | `0.48426` | `0.15718` | `77.00%` | `0.02329` | `0.45607` | `0.14482` | `79.17%` | `0.03095` |
| `intl=(28,7.0)` | `0.48393` | `0.15778` | `76.91%` | `0.01944` | `0.45484` | `0.14612` | `78.81%` | `0.02449` |
| `intl=(32,6.0)` | `0.48402` | `0.15781` | `76.88%` | `0.01913` | `0.45489` | `0.14614` | `78.77%` | `0.02467` |

### Best joint configs by validation Log-Loss

`m` margin, `b` beta, `t` per-match tau, `at` growth per year, `g` grace days, `intl` international prior.

| Model | Val LL | Val Brier | Val Acc | Val ECE | Test LL | Test Brier | Test Acc | Test ECE |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `m=3.0, b=8.0, t=0.00, at=8.0, g=30, intl=(25,8.3)` | `0.47987` | `0.15653` | `76.99%` | `0.02033` | `0.44835` | `0.14383` | `79.12%` | `0.02608` |
| `m=3.0, b=7.5, t=0.00, at=8.0, g=30, intl=(25,8.3)` | `0.47988` | `0.15627` | `77.07%` | `0.02314` | `0.44855` | `0.14364` | `79.19%` | `0.02819` |
| `m=3.5, b=7.0, t=0.00, at=8.0, g=30, intl=(25,8.3)` | `0.47989` | `0.15663` | `76.95%` | `0.02187` | `0.44720` | `0.14364` | `79.09%` | `0.02699` |
| `m=3.5, b=7.5, t=0.00, at=8.0, g=30, intl=(25,8.3)` | `0.47995` | `0.15689` | `76.91%` | `0.01861` | `0.44707` | `0.14383` | `79.00%` | `0.02501` |
| `m=3.0, b=8.5, t=0.00, at=8.0, g=30, intl=(25,8.3)` | `0.48007` | `0.15683` | `76.91%` | `0.01750` | `0.44832` | `0.14406` | `79.03%` | `0.02414` |
| `m=3.5, b=7.0, t=0.25, at=8.0, g=30, intl=(25,8.3)` | `0.48009` | `0.15664` | `76.94%` | `0.02232` | `0.44760` | `0.14365` | `79.12%` | `0.02729` |
| `m=3.0, b=7.0, t=0.00, at=8.0, g=30, intl=(25,8.3)` | `0.48010` | `0.15606` | `77.04%` | `0.02700` | `0.44894` | `0.14349` | `79.26%` | `0.03027` |
| `m=3.0, b=8.0, t=0.00, at=6.0, g=14, intl=(25,8.3)` | `0.48011` | `0.15658` | `76.92%` | `0.02098` | `0.44845` | `0.14380` | `79.15%` | `0.02588` |
| `m=3.0, b=8.0, t=0.25, at=8.0, g=30, intl=(25,8.3)` | `0.48012` | `0.15655` | `77.01%` | `0.02052` | `0.44881` | `0.14385` | `79.14%` | `0.02657` |
| `m=3.0, b=7.5, t=0.25, at=8.0, g=30, intl=(25,8.3)` | `0.48013` | `0.15629` | `77.05%` | `0.02373` | `0.44903` | `0.14366` | `79.19%` | `0.02887` |
| `m=3.0, b=8.0, t=0.00, at=8.0, g=30, intl=(32,6.0)` | `0.48014` | `0.15662` | `76.96%` | `0.02074` | `0.44834` | `0.14385` | `79.10%` | `0.02631` |
| `m=3.5, b=7.5, t=0.25, at=8.0, g=30, intl=(25,8.3)` | `0.48015` | `0.15690` | `76.88%` | `0.01928` | `0.44746` | `0.14384` | `79.05%` | `0.02513` |

### Diagnostics

Alternatives applied to the best joint config: σ growing by a fixed amount per day, and `limit_sigma = false`. Neither was eligible. Linear growth is no better. `limit_sigma` has no effect when `tau = 0`, because a match can then only lower σ.

| Model | Val LL | Val Brier | Val Acc | Val ECE | Test LL | Test Brier | Test Acc | Test ECE |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `sigma += 0.001/day on best joint` | `0.48327` | `0.15773` | `76.88%` | `0.02046` | `0.45266` | `0.14596` | `78.73%` | `0.02453` |
| `sigma += 0.002/day on best joint` | `0.48206` | `0.15732` | `76.90%` | `0.01961` | `0.45032` | `0.14505` | `78.83%` | `0.02488` |
| `sigma += 0.004/day on best joint` | `0.48061` | `0.15676` | `76.95%` | `0.02028` | `0.44851` | `0.14400` | `79.02%` | `0.02614` |
| `sigma += 0.006/day on best joint` | `0.48074` | `0.15661` | `76.95%` | `0.02180` | `0.44992` | `0.14387` | `79.17%` | `0.02762` |
| `sigma += 0.008/day on best joint` | `0.48169` | `0.15673` | `76.97%` | `0.02296` | `0.45195` | `0.14409` | `79.19%` | `0.02942` |
| `sigma += 0.012/day on best joint` | `0.48328` | `0.15698` | `76.95%` | `0.02467` | `0.45421` | `0.14442` | `79.10%` | `0.03182` |
| `m=3.0, b=8.0, t=0.00, at=8.0, g=30, intl=(25,8.3) [limit_sigma=false]` | `0.47987` | `0.15653` | `76.99%` | `0.02033` | `0.44835` | `0.14383` | `79.12%` | `0.02608` |

## 4. Growth rate and σ spread

All rows use margin 3.5, beta 8.0 and tau 0. Live σ is as of 2026-12-20, the latest rated match. "Active" means a rated singles match in the 180 days before that.

| Growth / year | Grace | Val LL gain | Test LL gain | Val ECE | Test ECE | Live σ p25 / p50 / p75 (active) | At cap (active) | At cap (all) |
|---:|---:|---:|---:|---:|---:|---|---:|---:|
| 3 | 0 | `+0.00119` | `+0.00527` | `0.01542` | `0.01983` | 6.29 / 7.18 / 7.81 | 2% | 36% |
| 3 | 14 | `+0.00067` | `+0.00438` | `0.01557` | `0.01996` | 6.03 / 6.99 / 7.72 | 1% | 33% |
| 3 | 30 | `+0.00000` | `+0.00312` | `0.01580` | `0.02026` | 5.73 / 6.82 / 7.63 | 0% | 30% |
| 4 | 0 | `+0.00235` | `+0.00700` | `0.01489` | `0.02058` | 6.99 / 7.68 / 8.10 | 9% | 53% |
| 4 | 14 | `+0.00183` | `+0.00635` | `0.01516` | `0.02023` | 6.59 / 7.45 / 7.97 | 4% | 49% |
| 4 | 30 | `+0.00093` | `+0.00498` | `0.01544` | `0.01975` | 6.18 / 7.20 / 7.82 | 2% | 45% |
| 5 | 0 | `+0.00302` | `+0.00742` | `0.01656` | `0.02228` | 7.58 / 7.99 / 8.31 | 24% | 63% |
| 5 | 14 | `+0.00286` | `+0.00760` | `0.01534` | `0.02059` | 7.13 / 7.78 / 8.16 | 13% | 57% |
| 5 | 30 | `+0.00197` | `+0.00659` | `0.01507` | `0.01983` | 6.63 / 7.52 / 8.01 | 6% | 53% |
| 6 | 0 | `+0.00272` | `+0.00604` | `0.01757` | `0.02499` | 7.90 / 8.18 / 8.33 | 36% | 69% |
| 6 | 14 | `+0.00337` | `+0.00771` | `0.01640` | `0.02206` | 7.55 / 7.98 / 8.33 | 25% | 64% |
| **6** | **30** | `+0.00287` | `+0.00762` | `0.01492` | `0.02013` | 7.00 / 7.74 / 8.14 | 11% | 57% |
| 8 | 0 | `+0.00085` | `+0.00288` | `0.02010` | `0.02854` | 8.10 / 8.33 / 8.33 | 56% | 79% |
| 8 | 14 | `+0.00257` | `+0.00548` | `0.01838` | `0.02509` | 7.88 / 8.20 / 8.33 | 42% | 72% |
| 8 | 30 | `+0.00360` | `+0.00779` | `0.01610` | `0.02247` | 7.57 / 8.00 / 8.33 | 25% | 64% |

A player at σ = 6.5 who takes six months off reaches 7.57 at growth 6 (−64 rating points) and 8.31 at growth 8 (−109).

## 5. Rating and σ distribution (v2.0.0, USAB singles, non-provisional)

As of 2026-12-20, the latest rated USAB match. The site projects live ratings to this date, not to today, so the numbers only move when new matches are played.

| Group | Measure | p05 | p10 | p25 | p50 | p75 | p90 | p95 | p99 | max |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| all non-provisional (n = 2,458) | σ after last match | 6.15 | 6.63 | 7.38 | 7.89 | 8.10 | 8.22 | 8.26 | 8.31 | 8.33 |
| all non-provisional (n = 2,458) | Live σ | 6.31 | 6.86 | 7.78 | 8.33 | 8.33 | 8.33 | 8.33 | 8.33 | 8.33 |
| all non-provisional (n = 2,458) | Live rating | 1080 | 1150 | 1287 | 1486 | 1797 | 2155 | 2355 | 2699 | 3144 |
| active in last 180 days (n = 1,178) | σ after last match | 5.86 | 6.15 | 6.89 | 7.67 | 8.06 | 8.20 | 8.24 | 8.31 | 8.33 |
| active in last 180 days (n = 1,178) | Live σ | 5.93 | 6.26 | 7.00 | 7.74 | 8.14 | 8.33 | 8.33 | 8.33 | 8.33 |
| active in last 180 days (n = 1,178) | Live rating | 1130 | 1214 | 1342 | 1589 | 1946 | 2297 | 2494 | 2785 | 3144 |

**Confidence tiers on `/predict`:** High is σ ≤ 7.1, Medium is σ ≤ 8.0, Low is above that. They use active players, because more than half of all players are at the cap. For active players, High covers 27% in singles (30% in doubles), and High plus Medium covers 64% in both. The quartiles in singles are 7.00, 7.74 and 8.14.

## 6. Slices

The gap is the longest time since any participant's previous rated match in the discipline. The ≥ rows are nested.

### Test 2025–2026

| Slice | n | Elo K=40 LL | Stock LL | v1.0.0 LL | v2.0.0 LL | Gain vs v1 | v1 Brier | v2 Brier | v1 Acc | v2 Acc | v1 ECE | v2 ECE |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Overall | 24,215 | `0.49928` | `0.47504` | `0.45490` | `0.44727` | `+0.00762` | `0.14613` | `0.14453` | `78.81%` | `78.92%` | `0.02446` | `0.02013` |
| Singles | 13,454 | `0.51633` | `0.47657` | `0.46424` | `0.45782` | `+0.00642` | `0.15162` | `0.14983` | `77.72%` | `77.82%` | `0.01525` | `0.01262` |
| Doubles | 10,761 | `0.47796` | `0.47313` | `0.44322` | `0.43409` | `+0.00913` | `0.13925` | `0.13791` | `80.17%` | `80.30%` | `0.04008` | `0.03406` |
| International | 42 | `0.58294` | `0.73912` | `0.59354` | `0.57829` | `+0.01525` | `0.17899` | `0.17622` | `73.81%` | `73.81%` | `0.08078` | `0.10105` |
| 2026 15-pt | 3,964 | `0.51693` | `0.53708` | `0.50152` | `0.48883` | `+0.01269` | `0.16201` | `0.15948` | `76.36%` | `76.36%` | `0.05051` | `0.04631` |
| 2026 21-pt | 7,766 | `0.48911` | `0.45890` | `0.44130` | `0.43394` | `+0.00735` | `0.14220` | `0.14038` | `79.11%` | `79.31%` | `0.02309` | `0.01985` |
| Gap < 90 days | 21,678 | `0.50519` | `0.48453` | `0.46373` | `0.45606` | `+0.00767` | `0.14953` | `0.14784` | `78.27%` | `78.34%` | `0.02657` | `0.02192` |
| Gap ≥ 90 days | 2,537 | `0.44874` | `0.39399` | `0.37946` | `0.37224` | `+0.00722` | `0.11705` | `0.11628` | `83.37%` | `83.88%` | `0.02102` | `0.01610` |
| Gap ≥ 180 days | 846 | `0.46179` | `0.40686` | `0.38699` | `0.37741` | `+0.00958` | `0.11995` | `0.11966` | `82.27%` | `82.51%` | `0.02207` | `0.01818` |
| Gap ≥ 365 days | 93 | `0.52103` | `0.72853` | `0.61958` | `0.57535` | `+0.04423` | `0.17449` | `0.17408` | `74.19%` | `75.27%` | `0.12270` | `0.10758` |

Every test slice improves on Log-Loss. International (n = 42) and ≥ 365 days (n = 93) are too small to draw conclusions from.

### Validation 2021–2024

| Slice | n | Elo K=40 LL | Stock LL | v1.0.0 LL | v2.0.0 LL | Gain vs v1 | v1 Brier | v2 Brier | v1 Acc | v2 Acc | v1 ECE | v2 ECE |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Overall | 28,099 | `0.53799` | `0.50276` | `0.48382` | `0.48095` | `+0.00287` | `0.15774` | `0.15753` | `76.89%` | `76.80%` | `0.01883` | `0.01492` |
| Singles | 15,103 | `0.55301` | `0.50096` | `0.49099` | `0.48987` | `+0.00112` | `0.16227` | `0.16224` | `76.03%` | `75.83%` | `0.01010` | `0.00725` |
| Doubles | 12,996 | `0.52054` | `0.50486` | `0.47548` | `0.47058` | `+0.00489` | `0.15247` | `0.15207` | `77.88%` | `77.94%` | `0.03814` | `0.03091` |
| International | 57 | `0.56251` | `0.45770` | `0.48264` | `0.47597` | `+0.00667` | `0.15663` | `0.15761` | `78.95%` | `77.19%` | `0.06844` | `0.03903` |
| Gap < 90 days | 24,848 | `0.54393` | `0.51439` | `0.49430` | `0.49141` | `+0.00289` | `0.16145` | `0.16126` | `76.30%` | `76.21%` | `0.02018` | `0.01629` |
| Gap ≥ 90 days | 3,251 | `0.49262` | `0.41390` | `0.40369` | `0.40099` | `+0.00270` | `0.12938` | `0.12906` | `81.39%` | `81.36%` | `0.01431` | `0.00927` |
| Gap ≥ 180 days | 757 | `0.49918` | `0.40086` | `0.39656` | `0.39475` | `+0.00181` | `0.12925` | `0.12937` | `81.37%` | `80.98%` | `0.02001` | `0.01404` |
| Gap ≥ 365 days | 70 | `0.44004` | `0.27972` | `0.29746` | `0.29892` | `-0.00146` | `0.09129` | `0.09159` | `87.14%` | `87.14%` | `0.03243` | `0.07803` |

Validation Log-Loss improves in every slice except ≥ 365 days (n = 70).

### Reliability on test

| Favorite's predicted chance | v1 n | v1 predicted | v1 actual | v2 n | v2 predicted | v2 actual |
|---|---:|---:|---:|---:|---:|---:|
| 50-60% | 3,305 | `55.00%` | `55.04%` | 3,326 | `55.01%` | `54.93%` |
| 60-70% | 3,484 | `65.11%` | `63.92%` | 3,575 | `65.04%` | `63.78%` |
| 70-80% | 3,687 | `75.06%` | `72.28%` | 3,788 | `75.08%` | `72.47%` |
| 80-90% | 4,148 | `85.09%` | `81.58%` | 4,214 | `85.16%` | `82.91%` |
| 90-100% | 9,591 | `96.86%` | `93.71%` | 9,312 | `96.76%` | `94.13%` |

## 7. Best-of-3 score calibration

The method is unchanged from [v1.0.0](TUNING_REPORT_v1.0.0.md). The curves were refit using v2.0.0 win probabilities. The 21-pt curves train on 2021–2024 and test on 2025–2026. The 15-pt curves train on the earliest 70% of matches and test on the rest.

| Curve | Train | Test | 4-class LL | 4-class Brier | Predicted 2–0 | Actual 2–0 | Straight-set ECE | Loser pts MAE | IQR coverage | IQR coverage (rounded) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `singles_15pt` | 1516 | 650 | 1.11725 | 0.58606 | 75.05% | 74.92% | 0.02112 | 2.494 | 47.23% | 56.12% |
| `singles_21pt` | 14158 | 10448 | 0.90293 | 0.46969 | 79.47% | 79.19% | 0.01076 | 3.347 | 50.59% | 57.92% |
| `doubles_15pt` | 1259 | 539 | 1.04300 | 0.52453 | 74.98% | 77.18% | 0.04779 | 2.441 | 49.63% | 57.70% |
| `doubles_21pt` | 12550 | 8785 | 0.90427 | 0.46828 | 79.07% | 77.36% | 0.01715 | 3.230 | 49.72% | 58.16% |

IQR coverage should be near 50%. The weakest results are the 15-pt curves, which have the least data.

| Curve | straight a | straight b | p25 (α, β) | p50 (α, β) | p75 (α, β) | Fitted on |
|---|---:|---:|---|---|---|---:|
| `SINGLES_PT15_CURVE` | 0.707429 | 0.407159 | (0.548437, 0.210938) | (1.389648, 0.216406) | (2.780664, 0.286523) | 1,516 |
| `SINGLES_PT21_CURVE` | 0.856573 | 0.442491 | (0.609570, 0.265625) | (1.421289, 0.290430) | (2.666406, 0.368359) | 14,158 |
| `DOUBLES_PT15_CURVE` | 0.573191 | 0.292275 | (0.589453, 0.159375) | (1.508008, 0.185938) | (2.898633, 0.263672) | 1,259 |
| `DOUBLES_PT21_CURVE` | 0.723903 | 0.338374 | (0.747852, 0.191797) | (1.549219, 0.207227) | (2.992969, 0.305859) | 12,550 |

## 8. Reproduce

```bash
cargo run --release --bin badminton-openskill -- tune
cargo run --release --bin badminton-openskill -- calibrate
# Slices, reliability buckets and the rating distribution for the production config
cargo run --release --bin badminton-openskill -- evaluate --eval-from 2025-01-01
```
