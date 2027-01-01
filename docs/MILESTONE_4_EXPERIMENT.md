# Milestone 4 Experiment: Margin-Based Rating Rules

**Status: experiment only. Nothing here is adopted, and production still runs `production_v2_0_0()`.** The rules, plan and pass marks are in [SPEC Section 11](SPEC.md), which was committed before any result was computed.

**Result:** rule C, which predicts the margin from the two current ratings, beats today's rule by **0.043** Log-Loss on validation and **0.040** on test. The bar is `0.002`. Rule D is the same rule in practice. Rule E misses the bar. Rule B clears it, but predicts repeat opponents worse than today's rule, which is the case it was meant to fix.

**Not settled yet:** the club simulation has to be rerun with these constants. The USAB data has no near-daily opponents, so it cannot test that case.

## 1. Against the pass marks

| Rule | Val gain | Test gain | Val ECE | Test ECE | Accuracy marks |
|---|---:|---:|---:|---:|---|
| A (v2.0.0) | `+0.00000` | `+0.00000` | `0.01492` | `0.02013` | baseline |
| A* (control) | `+0.01381` | `+0.01251` | `0.01059` | `0.00773` | meets them, but not a candidate |
| B | `+0.00913` | `+0.00995` | `0.00830` | `0.00957` | **pass** |
| C | `+0.04318` | `+0.04043` | `0.01425` | `0.01723` | **pass** |
| D | `+0.04315` | `+0.04040` | `0.01407` | `0.01716` | **pass** |
| E | `+0.00137` | `+0.00095` | `0.01287` | `0.01816` | fail (Log-Loss) |
| E′ | `+0.00146` | `+0.00117` | `0.01238` | `0.01768` | fail (Log-Loss) |

Gains are Log-Loss improvements over v2.0.0. The third pass mark, the club simulation, is still open for every rule.

**How much is the new rule, and how much is retuning?** The control A\* is today's rule with `beta`, `margin` and a probability scale retuned the same way. It gains `+0.01251` on test, so about a third of rule C's gain is available without changing the rule. Rule C is still `0.02792` better than A\*.

> [!WARNING]
> The 2025–2026 test set already influenced v2.0.0's settings, so test results are slightly optimistic for the baseline.

## 2. Data check

The local database gives exactly the published v2.0.0 numbers: 4,829 players and 77,134 matches (74,061 rated USAB matches), validation Log-Loss `0.48095` and ECE `0.01492` on 28,099 matches, test `0.44727` and `0.02013` on 24,215.

## 3. Full results

### Validation 2021–2024

| Rule | Log-Loss | Brier | Accuracy | ECE | Gain, 95% by match | Gain, 95% by match day | Margin error |
|---|---:|---:|---:|---:|---|---|---:|
| A (v2.0.0) | `0.48095` | `0.15753` | `76.80%` | `0.01492` | – | – | `0.2183` |
| A* (control) | `0.46714` | `0.15342` | `77.41%` | `0.01059` | `+0.0120` to `+0.0156` | `+0.0119` to `+0.0158` | `0.2140` |
| B | `0.47182` | `0.15541` | `76.97%` | `0.00830` | `+0.0074` to `+0.0109` | `+0.0071` to `+0.0113` | `0.2155` |
| C | `0.43777` | `0.14268` | `79.24%` | `0.01425` | `+0.0398` to `+0.0468` | `+0.0394` to `+0.0473` | `0.1940` |
| D | `0.43780` | `0.14269` | `79.22%` | `0.01407` | `+0.0398` to `+0.0468` | `+0.0394` to `+0.0472` | `0.1940` |
| E | `0.47958` | `0.15731` | `76.79%` | `0.01287` | `+0.0006` to `+0.0021` | `+0.0007` to `+0.0022` | `0.2179` |
| E′ | `0.47949` | `0.15733` | `76.77%` | `0.01238` | `+0.0007` to `+0.0022` | `+0.0007` to `+0.0023` | `0.2179` |

### Test 2025–2026

| Rule | Log-Loss | Brier | Accuracy | ECE | Gain, 95% by match | Gain, 95% by match day | Margin error |
|---|---:|---:|---:|---:|---|---|---:|
| A (v2.0.0) | `0.44727` | `0.14453` | `78.92%` | `0.02013` | – | – | `0.2110` |
| A* (control) | `0.43476` | `0.14160` | `79.25%` | `0.00773` | `+0.0104` to `+0.0146` | `+0.0097` to `+0.0159` | `0.2077` |
| B | `0.43733` | `0.14259` | `79.15%` | `0.00957` | `+0.0079` to `+0.0120` | `+0.0072` to `+0.0130` | `0.2086` |
| C | `0.40685` | `0.13104` | `81.12%` | `0.01723` | `+0.0364` to `+0.0445` | `+0.0350` to `+0.0463` | `0.1888` |
| D | `0.40688` | `0.13105` | `81.11%` | `0.01716` | `+0.0363` to `+0.0445` | `+0.0350` to `+0.0463` | `0.1888` |
| E | `0.44632` | `0.14434` | `78.88%` | `0.01816` | `+0.0002` to `+0.0017` | `+0.0001` to `+0.0019` | `0.2107` |
| E′ | `0.44611` | `0.14436` | `78.82%` | `0.01768` | `+0.0003` to `+0.0019` | `+0.0003` to `+0.0021` | `0.2107` |

Intervals come from 2,000 paired bootstrap samples. Resampling whole match days allows for results on the same day being related. Margin error is the mean `|m − E(z)|`, with each rule's curve fitted on validation from its own ratings.

### Repeat opponents and falling winners

| Rule | Val gain, k > 1 | Test gain, k > 1 | Test ECE, k > 1 | Winners whose shown rating fell (test) | Same, with the display-only limit |
|---|---:|---:|---:|---:|---:|
| A (v2.0.0) | `+0.00000` | `+0.00000` | `0.01677` | `0.0%` | `0.0%` |
| A* (control) | `+0.00365` | `+0.00680` | `0.00896` | `0.0%` | `0.0%` |
| B | `-0.00489` | `-0.00100` | `0.01275` | `2.9%` | `3.2%` |
| C | `+0.01276` | `+0.01642` | `0.03597` | `18.3%` | `19.2%` |
| D | `+0.01261` | `+0.01637` | `0.03580` | `18.3%` | `19.2%` |
| E | `-0.00240` | `-0.00139` | `0.01364` | `0.0%` | `0.0%` |
| E′ | `-0.00232` | `-0.00146` | `0.01119` | `0.0%` | `0.0%` |

Matches with `k > 1` are 16.9% of validation (4,757) and 20.5% of test.

### Slices, test Log-Loss (ECE)

| Slice | n | A (v2.0.0) | A* (control) | B | C | D | E | E′ |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Singles | 13,454 | `0.4578` (`0.013`) | `0.4490` (`0.010`) | `0.4515` (`0.013`) | `0.4225` (`0.033`) | `0.4225` (`0.033`) | `0.4572` (`0.008`) | `0.4571` (`0.008`) |
| Doubles | 10,761 | `0.4341` (`0.034`) | `0.4169` (`0.010`) | `0.4196` (`0.015`) | `0.3873` (`0.008`) | `0.3874` (`0.008`) | `0.4327` (`0.030`) | `0.4324` (`0.030`) |
| International | 42 | `0.5783` (`0.101`) | `0.5345` (`0.106`) | `0.5641` (`0.095`) | `0.4963` (`0.119`) | `0.4967` (`0.119`) | `0.5915` (`0.078`) | `0.5922` (`0.131`) |
| 2026 15-pt | 3,964 | `0.4888` (`0.046`) | `0.4721` (`0.021`) | `0.4725` (`0.021`) | `0.4409` (`0.015`) | `0.4410` (`0.016`) | `0.4871` (`0.043`) | `0.4866` (`0.042`) |
| 2026 21-pt | 7,766 | `0.4339` (`0.020`) | `0.4234` (`0.012`) | `0.4274` (`0.009`) | `0.4007` (`0.026`) | `0.4008` (`0.026`) | `0.4333` (`0.016`) | `0.4334` (`0.017`) |
| Gap < 90 days | 21,678 | `0.4561` (`0.022`) | `0.4431` (`0.007`) | `0.4460` (`0.010`) | `0.4153` (`0.019`) | `0.4153` (`0.018`) | `0.4551` (`0.020`) | `0.4549` (`0.019`) |
| Gap ≥ 90 days | 2,537 | `0.3722` (`0.016`) | `0.3637` (`0.017`) | `0.3636` (`0.021`) | `0.3349` (`0.015`) | `0.3349` (`0.016`) | `0.3712` (`0.015`) | `0.3708` (`0.016`) |
| Gap ≥ 180 days | 846 | `0.3774` (`0.018`) | `0.3677` (`0.019`) | `0.3694` (`0.032`) | `0.3332` (`0.014`) | `0.3333` (`0.013`) | `0.3761` (`0.015`) | `0.3753` (`0.014`) |
| Gap ≥ 365 days | 93 | `0.5753` (`0.108`) | `0.5193` (`0.102`) | `0.5046` (`0.083`) | `0.4196` (`0.046`) | `0.4197` (`0.046`) | `0.5585` (`0.106`) | `0.5538` (`0.108`) |

### Slices, validation Log-Loss (ECE)

| Slice | n | A (v2.0.0) | A* (control) | B | C | D | E | E′ |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Singles | 15,103 | `0.4899` (`0.007`) | `0.4796` (`0.016`) | `0.4855` (`0.016`) | `0.4494` (`0.029`) | `0.4494` (`0.028`) | `0.4891` (`0.004`) | `0.4891` (`0.005`) |
| Doubles | 12,996 | `0.4706` (`0.031`) | `0.4527` (`0.007`) | `0.4560` (`0.008`) | `0.4243` (`0.017`) | `0.4243` (`0.016`) | `0.4686` (`0.030`) | `0.4683` (`0.029`) |
| International | 57 | `0.4760` (`0.039`) | `0.4301` (`0.030`) | `0.4569` (`0.113`) | `0.3659` (`0.095`) | `0.3658` (`0.088`) | `0.4875` (`0.047`) | `0.4868` (`0.061`) |
| Gap < 90 days | 24,848 | `0.4914` (`0.016`) | `0.4770` (`0.012`) | `0.4821` (`0.009`) | `0.4480` (`0.015`) | `0.4481` (`0.015`) | `0.4901` (`0.014`) | `0.4900` (`0.014`) |
| Gap ≥ 90 days | 3,251 | `0.4010` (`0.009`) | `0.3918` (`0.009`) | `0.3932` (`0.011`) | `0.3592` (`0.011`) | `0.3592` (`0.010`) | `0.3995` (`0.013`) | `0.3995` (`0.013`) |
| Gap ≥ 180 days | 757 | `0.3947` (`0.014`) | `0.3834` (`0.012`) | `0.3839` (`0.020`) | `0.3483` (`0.021`) | `0.3483` (`0.023`) | `0.3915` (`0.012`) | `0.3913` (`0.014`) |
| Gap ≥ 365 days | 70 | `0.2989` (`0.078`) | `0.2832` (`0.065`) | `0.2949` (`0.093`) | `0.2780` (`0.041`) | `0.2775` (`0.041`) | `0.2986` (`0.097`) | `0.2993` (`0.097`) |

Rule C improves Log-Loss in every slice. International and ≥ 365 days are too small to draw conclusions from.

**Calibration caveat.** Rule C's overall ECE passes, but it is worse than today's in singles (test `0.033` against `0.013`) and for repeat opponents (`0.036` against `0.017`). It is underconfident there: favorites win more often than it says. One `γ` is shared by singles and doubles. Fitting one per discipline is the obvious next step and was not tried.

## 4. Selected configs

All settings were chosen on validation. Everything not listed is as in `production_v2_0_0()`.

| Rule | Selected config | γ | Val Log-Loss with the spec's first guesses |
|---|---|---:|---:|
| A* (control) | `A beta=5 margin=Some(2.0)` | `0.6921` | `0.48095` |
| B | `B beta=5 lambda=0.5 sigma=PL curve=refit Erf/Quadratic pair-window=365d` | `0.7822` | `0.48468` |
| C | `C beta=5 lambda=1.5 sigma=margin curve=refit Erf/Quadratic` | `0.7860` | `0.45188` |
| D | `D beta=5 lambda=1.5 sigma=margin curve=refit Erf/Quadratic half=40 pair-window=365d` | `0.7862` | `0.45230` |
| E | `E beta=8 w=1/(k+0) pair-window=365d` | `1.0000` | `0.48005` |
| E′ | `E' beta=8 w=1/(k+0) pair-window=365d` | `1.0000` | `0.48001` |

`sigma=margin` shrinks `σ` with the variant in SPEC Section 11.2, and `sigma=PL` uses Plackett-Luce's `σ`. `curve=refit` means the curves were fitted from rule A's ratings, then once more from the rule's own.

### Rule C, for the club simulation

`beta = 5`, `λ = 1.5`, `σ` from the margin variant, `E(z) = a (2Φ(bz) − 1)`, `E′(z) = 2ab φ(bz)`, `V(z) = v0 + v1 z²`, and `p = Φ(0.7860 z)`.

| Curve | a | b | v0 | v1 |
|---|---:|---:|---:|---:|
| Singles | `0.707914` | `0.441088` | `0.077953` | `-0.004537` |
| Doubles | `0.678668` | `0.331051` | `0.064656` | `-0.002172` |

The best rule C that keeps Plackett-Luce's `σ` has the same `beta` and `λ`, with `γ = 0.7425`. Its validation Log-Loss is `0.44293` (gain `+0.03802`) and its ECE `0.01185`. It was not scored on test. Its curves:

| Curve | a | b | v0 | v1 |
|---|---:|---:|---:|---:|
| Singles | `0.686586` | `0.430283` | `0.078395` | `-0.003753` |
| Doubles | `0.667716` | `0.336307` | `0.064823` | `-0.002084` |

### Rules E and E′

`beta = 8`, `margin = 3.5`, and `w = 1/k`, counting the pair's matches in the last 365 days. So the 2nd meeting within a year counts half and the 10th a tenth. The guessed `5/(k + 4)` scored `0.48005` on validation against `0.47958` for E with `1/k`.

## 5. What this does not show

- **Near-daily opponents.** No pair meets more than 12 times in the USAB data, and 89% of pairs meet once. How any rule behaves after 200 meetings rests on the simulation alone.
- **The Club ladder.** The local database has 10 club matches, so every number here is from the USAB ladder.
- **The uncertainty bonus.** The selected rule C shrinks `σ` much faster than today: the median for non-provisional singles players is 4.6 instead of 7.9. The shown rating is `μ − 3σ`, so an even split between two frequent opponents may lift both **more** than today. The simulation should run rule C with both `σ` versions, each with and without the display-only limit.
- **Shown ratings would shift for everyone.** Across non-provisional singles players the median shown rating goes from about 1502 to 1662 and the top from about 3149 to 2721 (stored ratings, before inactivity up to today). The score curves and confidence tiers on `/predict` would need to be fitted again.
- **Winners losing rating.** On test, 18.3% of winning players would see their shown rating fall under rule C: half of those by less than 6 points, 5% by more than 26, and the worst by 121. This is the open decision in SPEC Section 11.6.

## 6. Checks on the result

- **No leak from match order.** With every prediction made from ratings as of the start of its match day, rule C's gain is `+0.04340` on validation and `+0.04232` on test, no smaller than before.
- **Independent rewrite.** Rules A and C were written again from the spec in Python, outside this repository. Log-Loss agreed to within 0.00002 on both splits, and so did the share of winners who lost rating.
- **Same harness.** A unit test confirms that the experiment's rule A gives exactly the production evaluator's predictions.
- **Test used once.** The sweep cannot see matches after 2024. Each selected config was scored on test after the code was committed, and a repeat run gave identical output.

## 7. Differences from the plan, and what was left out

- **15-point curves.** Validation has only 4 scored matches played to 15 points, so their curves could not be fitted. They use the 21-point curves. Rule C still does better on 2026 15-point matches than today's rule (`0.4409` against `0.4888`).
- **Settings at the edge of their range.** The best `beta` (5) and `λ` (1.5) are at the edge of the planned ranges. Going further on validation only, rule C reached `0.43347` at `beta = 1`, a further gain of about 0.004. The selection was kept inside the plan. A wider sweep should come before any adoption.
- **Curve shapes.** The two forms of `E` and two of `V` were tried only on each rule's eight best configs.
- **Not swept:** the inactivity growth rate and grace period, the starting `σ`, and `margin` for rule E. The growth rate was tuned for rule A, so rule C might gain from its own.
- **Display-only limit.** It is implemented with `w = 5/(k + 4)`. Log-Loss cannot judge it. On this data it changes shown ratings by only about 15 points on average for rule C, because so few pairs meet often.

## 8. Reproduce

```bash
# Reads the local database, writes nothing. About 25 seconds.
cargo run --release --bin badminton-openskill -- tune-margin-rules               # validation only
cargo run --release --bin badminton-openskill -- tune-margin-rules --score-test  # also scores test
```
