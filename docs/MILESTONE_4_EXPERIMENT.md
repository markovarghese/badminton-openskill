# Milestone 4 Experiment: Margin-Based Rating Rules

**Status: experiment only. Nothing here is adopted, and production still runs `production_v2_0_0()`.** The rules, plan and pass marks are in [SPEC Section 11](SPEC.md), which was committed before any result was computed.

**Result:** rule C, which predicts the margin from the two current ratings, beats today's rule by **0.043** Log-Loss on validation and **0.040** on test. The bar is `0.002`. Rule D is the same rule in practice. Rule E misses the bar. Rule B clears it, but predicts repeat opponents worse than today's rule, which is the case it was meant to fix.

**Round 2 ([Section 9](#9-round-2-slower-σ-shrinkage)) did not produce a config to adopt.** Its best config on validation fails badly on test.

**Round 3 ([Section 10](#10-round-3-the-blend-and-three-locked-versions)) locked three versions** to be judged once, on matches played after 2027-01-01.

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

## 9. Round 2: slower `σ` shrinkage

Plan and changes to it: [SPEC Section 11.8](SPEC.md). Every config with full digits: [`milestone4_round2_configs.json`](milestone4_round2_configs.json), committed before test was scored.

> [!WARNING]
> **Neither check is independent any more.** Round 1 already scored rule C on test, and the club simulation shaped this round. Test has now been used twice.

**Result:** on validation the best `tau` is **0**, so the real matches give no support for a per-match `tau`. That pick **fails on test**: its Log-Loss is 0.115 worse than today's rule. Only `tau = 0.8` and `tau = 1.2` meet the marks on both splits.

| Config | Split | Log-Loss | Gain over today (95% by match day) | Accuracy | ECE | ECE singles | ECE doubles | ECE repeat pairs | Marks |
|---|---|---:|---|---:|---:|---:|---:|---:|---|
| round 1 | validation | `0.43777` | `+0.0432` (`+0.0394` to `+0.0473`) | `79.24%` | `0.01425` | `0.0291` | `0.0168` | `0.0327` | pass |
| round 1 | test | `0.40685` | `+0.0404` (`+0.0350` to `+0.0463`) | `81.12%` | `0.01723` | `0.0330` | `0.0083` | `0.0360` | pass |
| tau=0 | validation | `0.39588` | `+0.0851` (`+0.0782` to `+0.0926`) | `81.25%` | `0.01352` | `0.0123` | `0.0150` | `0.0276` | pass |
| tau=0 | test | `0.56193` | `-0.1147` (`-0.1627` to `-0.0704`) | `82.18%` | `0.02149` | `0.0339` | `0.0159` | `0.0278` | **fail** |
| tau=0.1 | validation | `0.39592` | `+0.0850` (`+0.0781` to `+0.0926`) | `81.27%` | `0.01250` | `0.0118` | `0.0133` | `0.0250` | pass |
| tau=0.1 | test | `0.56260` | `-0.1153` (`-0.1626` to `-0.0710`) | `82.13%` | `0.02129` | `0.0340` | `0.0149` | `0.0273` | **fail** |
| tau=0.15 | validation | `0.39601` | `+0.0849` (`+0.0781` to `+0.0925`) | `81.27%` | `0.01250` | `0.0117` | `0.0134` | `0.0233` | pass |
| tau=0.15 | test | `0.56667` | `-0.1194` (`-0.1677` to `-0.0750`) | `82.19%` | `0.02269` | `0.0377` | `0.0155` | `0.0297` | **fail** |
| tau=0.2 | validation | `0.39616` | `+0.0848` (`+0.0779` to `+0.0923`) | `81.28%` | `0.01112` | `0.0107` | `0.0116` | `0.0191` | pass |
| tau=0.2 | test | `0.55901` | `-0.1117` (`-0.1580` to `-0.0687`) | `82.22%` | `0.02238` | `0.0360` | `0.0155` | `0.0291` | **fail** |
| tau=0.25 | validation | `0.39650` | `+0.0845` (`+0.0775` to `+0.0919`) | `81.27%` | `0.01094` | `0.0109` | `0.0110` | `0.0182` | pass |
| tau=0.25 | test | `0.55572` | `-0.1084` (`-0.1528` to `-0.0669`) | `82.12%` | `0.02059` | `0.0331` | `0.0155` | `0.0255` | **fail** |
| tau=0.3 | validation | `0.39696` | `+0.0840` (`+0.0771` to `+0.0913`) | `81.35%` | `0.01081` | `0.0113` | `0.0102` | `0.0183` | pass |
| tau=0.3 | test | `0.54530` | `-0.0980` (`-0.1396` to `-0.0584`) | `82.01%` | `0.01849` | `0.0312` | `0.0128` | `0.0260` | **fail** |
| tau=0.5 | validation | `0.40028` | `+0.0807` (`+0.0739` to `+0.0879`) | `81.16%` | `0.01061` | `0.0125` | `0.0110` | `0.0198` | pass |
| tau=0.5 | test | `0.47602` | `-0.0287` (`-0.0608` to `-0.0009`) | `82.01%` | `0.01387` | `0.0226` | `0.0100` | `0.0204` | **fail** |
| tau=0.8 | validation | `0.40700` | `+0.0739` (`+0.0677` to `+0.0807`) | `80.70%` | `0.00902` | `0.0108` | `0.0096` | `0.0093` | pass |
| tau=0.8 | test | `0.39949` | `+0.0478` (`+0.0349` to `+0.0600`) | `82.02%` | `0.00815` | `0.0109` | `0.0099` | `0.0112` | pass |
| tau=1.2 | validation | `0.41577` | `+0.0652` (`+0.0593` to `+0.0715`) | `80.16%` | `0.00839` | `0.0104` | `0.0080` | `0.0076` | pass |
| tau=1.2 | test | `0.39610` | `+0.0512` (`+0.0429` to `+0.0602`) | `81.55%` | `0.00584` | `0.0050` | `0.0091` | `0.0067` | pass |
| tau=0 repeat-sigma | validation | `0.39602` | `+0.0849` (`+0.0780` to `+0.0924`) | `81.24%` | `0.01411` | `0.0125` | `0.0160` | `0.0239` | pass |
| tau=0 repeat-sigma | test | `0.52591` | `-0.0786` (`-0.1212` to `-0.0406`) | `82.23%` | `0.01910` | `0.0291` | `0.0156` | `0.0261` | **fail** |

| Config | Split | Median `σ`, singles / doubles | Points per `μ`, singles / doubles | Winners whose shown rating fell | Median drop | Largest drop |
|---|---|---:|---:|---:|---:|---:|
| round 1 | validation | `4.50` / `5.76` | `27` / `25` | `16.8%` | `8` | `168` |
| round 1 | test | `4.60` / `5.92` | `27` / `25` | `18.3%` | `7` | `165` |
| tau=0 | validation | `0.87` / `0.86` | `242` / `406` | `4.7%` | `6` | `109` |
| tau=0 | test | `0.92` / `0.92` | `242` / `406` | `8.4%` | `6` | `416` |
| tau=0.1 | validation | `0.86` / `0.87` | `242` / `405` | `9.3%` | `8` | `112` |
| tau=0.1 | test | `0.92` / `0.93` | `242` / `405` | `15.5%` | `8` | `420` |
| tau=0.15 | validation | `0.86` / `0.87` | `242` / `405` | `15.2%` | `12` | `114` |
| tau=0.15 | test | `0.91` / `0.92` | `242` / `405` | `22.2%` | `14` | `415` |
| tau=0.2 | validation | `0.86` / `0.89` | `240` / `405` | `19.2%` | `18` | `120` |
| tau=0.2 | test | `0.92` / `0.95` | `240` / `405` | `26.7%` | `20` | `425` |
| tau=0.25 | validation | `0.85` / `0.90` | `239` / `404` | `23.4%` | `24` | `130` |
| tau=0.25 | test | `0.89` / `0.94` | `239` / `404` | `30.3%` | `28` | `416` |
| tau=0.3 | validation | `0.89` / `1.01` | `237` / `336` | `27.6%` | `28` | `137` |
| tau=0.3 | test | `0.94` / `1.07` | `237` / `336` | `34.4%` | `32` | `288` |
| tau=0.5 | validation | `1.05` / `1.34` | `211` / `251` | `32.4%` | `39` | `188` |
| tau=0.5 | test | `1.09` / `1.39` | `211` / `251` | `37.4%` | `44` | `336` |
| tau=0.8 | validation | `1.32` / `1.84` | `201` / `211` | `31.3%` | `47` | `258` |
| tau=0.8 | test | `1.34` / `1.87` | `201` / `211` | `35.4%` | `54` | `309` |
| tau=1.2 | validation | `1.75` / `2.64` | `179` / `157` | `30.2%` | `49` | `317` |
| tau=1.2 | test | `1.76` / `2.66` | `179` / `157` | `33.6%` | `55` | `309` |
| tau=0 repeat-sigma | validation | `0.89` / `0.87` | `241` / `406` | `5.0%` | `7` | `110` |
| tau=0 repeat-sigma | test | `0.95` / `0.93` | `241` / `406` | `8.8%` | `7` | `430` |

Drops are in points that mean what they do today (see "Points" in SPEC Section 11.8), so round 1's are larger here than in Section 5. The marks are a gain of at least 0.002 and an ECE no worse than today's (`0.01492` on validation, `0.02013` on test).

### Why the validation pick fails on test

- **A few predictions are badly overconfident.** With `tau = 0`, 230 of 24,215 test matches (1%) were won by a player given less than a 0.1% chance. They add 0.187 to the Log-Loss, more than the whole loss against today's rule. Validation has 8 such matches. 212 of the 230 are singles and 195 are from 2026.
- **The rule cannot correct a wrong rating far from its opponent's.** `E(z)` flattens for large gaps, so its slope, and with it the update, goes to almost zero. This is the likely reason the errors build up over the years instead of correcting themselves. With these constants, a player rated 1.4 `z` too low with `σ` around 1.4 gains only about 15 points from a clear upset win.
- **A larger `tau` limits this** by keeping `σ` up: 135 such matches at `tau = 0.5`, 30 at 0.8 and 13 at 1.2.
- **It is not a coding error.** The separate Python version gives the same Log-Loss on both splits to within 0.00007, for four of the configs.

Validation alone therefore chose the wrong `tau`. Choosing 0.8 or 1.2 now would be choosing on test.

### What else round 2 showed

- **Why round 1 understated favorites.** One cause is clear: singles and doubles shared one `γ`. The other is likely: its flat curve made ratings spread out too slowly. With a steeper `b`, `λ` below 1 and a `γ` per discipline, singles ECE on validation falls from 0.029 to 0.012. Repeat pairs improve less at `tau = 0` (0.033 to 0.028) but reach 0.009 at `tau = 0.8`. These changes were made together, so their shares are not known.
- **A wider starting uncertainty predicts better.** The best `b` is 5 to 10 times round 1's, which has the same effect as a much larger starting `σ`. This is where most of the validation gain comes from.
- **Separate `λ` is worthwhile.** Singles prefer about 0.75 and doubles about 0.5.
- **Repeat-weighted `σ` does no harm on validation** (0.00014 worse). It fails on test like `tau = 0`, on which it is based.

### Not done

- No fix for the flat part of the curve was tried, because it would have been designed on test results. Candidates are a minimum slope in the update, or a cap on how certain a prediction may be.
- The plan's sweep of `beta` and the starting `σ` was replaced by `b`, which covers the same choice.
- `a` was not tuned, and the other five curve shapes were tried only at the pick's settings.
- 15-point matches still use the 21-point curves.
- The shown rating would need a new design. At these points per `μ`, a newcomer's `3σ` is worth thousands of points, so `μ − 3σ` with 20 points per `μ` cannot simply be rescaled.

### Reproduce

```bash
# About 20 seconds each. Reads the local database, writes nothing.
cargo run --release --bin badminton-openskill -- tune-margin-round2
cargo run --release --bin badminton-openskill -- tune-margin-round2 --score docs/milestone4_round2_configs.json
```

Round 1's command still gives its published validation results with the round 2 code, to within 2e-14.

## 10. Round 3: the blend, and three locked versions

Plan and choice rule, committed before any result: [SPEC Section 11.9](SPEC.md). Everything here uses 2021–2024 only. The blend was **not** scored on 2025–2026, and that split is retired.

**Result:** the choice rule picks **`tau = 0.75`**, `λ = 1.7`. It gains 0.047 over today's rule on validation, a little more than round 1. It is now locked with round 1's rule C and round 2's `tau = 0.8`, to be judged on the first 5,000 scored matches played after 2027-01-01 ([SPEC Section 11.10](SPEC.md)). The target was first 10,000. It was halved, before any new match was scored, to cut the wait to roughly 5 to 9 months.

| Rule | λ | Log-Loss | Gain over today (95% by match day) | Gain 2021–22 | Gain 2023–24 | Accuracy | ECE | ECE singles | ECE doubles | ECE repeat pairs |
|---|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|
| today (v2.0.0) | – | `0.48095` | – | `+0.0000` | `+0.0000` | `76.80%` | `0.01492` | `0.0072` | `0.0309` | `0.0056` |
| round 1 C | 1.5 | `0.43777` | `+0.0432` (`+0.0394` to `+0.0473`) | `+0.0416` | `+0.0438` | `79.24%` | `0.01425` | `0.0291` | `0.0168` | `0.0327` |
| round 2, tau 0.8 | 0.72 / 0.53 | `0.40700` | `+0.0739` (`+0.0677` to `+0.0807`) | `+0.0680` | `+0.0763` | `80.70%` | `0.00902` | `0.0108` | `0.0096` | `0.0093` |
| blend tau=0 | 1.9 | `0.43310` | `+0.0479` (`+0.0436` to `+0.0525`) | `+0.0477` | `+0.0479` | `79.37%` | `0.01090` | `0.0124` | `0.0091` | `0.0151` |
| blend tau=0.3 | 1.8 | `0.43316` | `+0.0478` (`+0.0436` to `+0.0523`) | `+0.0476` | `+0.0479` | `79.38%` | `0.01064` | `0.0124` | `0.0087` | `0.0157` |
| blend tau=0.5 | 1.8 | `0.43350` | `+0.0475` (`+0.0431` to `+0.0520`) | `+0.0476` | `+0.0474` | `79.38%` | `0.01005` | `0.0114` | `0.0085` | `0.0144` |
| **blend tau=0.75** | 1.7 | `0.43433` | `+0.0466` (`+0.0422` to `+0.0511`) | `+0.0470` | `+0.0465` | `79.37%` | `0.00988` | `0.0116` | `0.0079` | `0.0119` |
| blend tau=1 | 1.6 | `0.43558` | `+0.0454` (`+0.0410` to `+0.0498`) | `+0.0458` | `+0.0452` | `79.27%` | `0.00956` | `0.0109` | `0.0081` | `0.0105` |
| blend tau=1.25 | 1.6 | `0.43701` | `+0.0439` (`+0.0395` to `+0.0484`) | `+0.0447` | `+0.0436` | `79.12%` | `0.00918` | `0.0101` | `0.0081` | `0.0109` |
| blend tau=1.5 | 1.5 | `0.43852` | `+0.0424` (`+0.0380` to `+0.0469`) | `+0.0429` | `+0.0423` | `79.01%` | `0.00854` | `0.0100` | `0.0080` | `0.0091` |
| blend tau=2 | 1.5 | `0.44155` | `+0.0394` (`+0.0348` to `+0.0442`) | `+0.0398` | `+0.0392` | `78.73%` | `0.00826` | `0.0103` | `0.0085` | `0.0053` |
| blend tau=2.5 | 1.2 / 1.6 | `0.44282` | `+0.0381` (`+0.0337` to `+0.0428`) | `+0.0370` | `+0.0386` | `78.70%` | `0.00797` | `0.0100` | `0.0066` | `0.0069` |
| blend tau=3 | 1.2 / 1.6 | `0.44395` | `+0.0370` (`+0.0324` to `+0.0418`) | `+0.0359` | `+0.0374` | `78.70%` | `0.00933` | `0.0116` | `0.0066` | `0.0065` |

| Rule | Favorites over 99% | Upsets | Expected | Most by chance | Ratio | Median `σ`, singles / doubles | Winners whose rating fell | Median / largest drop |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| today (v2.0.0) | 2,278 | 40 | 7.5 | 12.0 | `5.32` | `7.84` / `7.83` | `0.0%` | `0` / `0` |
| round 1 C | 2,659 | 16 | 7.8 | 12.4 | `2.04` | `4.50` / `5.76` | `16.8%` | `8` / `168` |
| round 2, tau 0.8 | 3,904 | 17 | 10.6 | 15.9 | `1.61` | `1.32` / `1.84` | `31.3%` | `47` / `258` |
| blend tau=0 | 2,746 | 17 | 8.6 | 13.5 | `1.97` | `4.55` / `5.86` | `20.8%` | `10` / `199` |
| blend tau=0.3 | 2,738 | 17 | 8.7 | 13.5 | `1.95` | `4.58` / `5.92` | `20.9%` | `10` / `207` |
| blend tau=0.5 | 2,718 | 17 | 8.6 | 13.4 | `1.97` | `4.66` / `6.07` | `22.1%` | `11` / `217` |
| **blend tau=0.75** | 2,679 | 16 | 8.6 | 13.4 | `1.86` | `4.82` / `6.30` | `22.7%` | `12` / `233` |
| blend tau=1 | 2,637 | 15 | 8.6 | 13.4 | `1.74` | `5.02` / `6.63` | `23.1%` | `13` / `246` |
| blend tau=1.25 | 2,603 | 20 | 8.6 | 13.4 | `2.32` | `5.28` / `7.03` | `24.0%` | `14` / `261` |
| blend tau=1.5 | 2,521 | 20 | 8.3 | 13.0 | `2.42` | `5.54` / `7.41` | `23.9%` | `15` / `268` |
| blend tau=2 | 2,426 | 20 | 7.9 | 12.5 | `2.53` | `6.19` / `8.01` | `24.9%` | `16` / `291` |
| blend tau=2.5 | 2,386 | 19 | 7.8 | 12.4 | `2.42` | `6.80` / `8.06` | `24.7%` | `16` / `309` |
| blend tau=3 | 2,366 | 18 | 7.8 | 12.4 | `2.31` | `7.41` / `8.06` | `25.1%` | `17` / `292` |

Two values of `λ` are singles / doubles. Drops are in points that mean what they do today.

### How the choice rule applied

1. **Marks:** every blend passes.
2. **Overconfidence:** every blend fails, and so does today's rule (40 upsets where 7.5 were expected). The fallback written down in advance therefore applied: a ratio no higher than today's. Every blend passes that.
3. **Getting worse over time:** every blend passes.
4. **`tau` of at least 0.5**, then the largest within 0.001 of the best Log-Loss (`0.43350` at `tau = 0.5`): **`tau = 0.75`** at `0.43433`. `tau = 1.0`, the simulation's favorite, is at `0.43558`, just too far.

The rule was followed without changes. **Checks 2 and 3 turned out weak:** round 2's `tau = 0`, which failed badly on test, would have passed the fallback (ratio 3.38) and check 3. They would not have caught that failure. Holding the scale fixed is what separates the blend from it.

### How fast a wrong rating recovers

The rating of 128 players was made 200 points too low at the start of 2023. Median share of the error still left:

| Rule | After 10 matches | After 20 matches |
|---|---:|---:|
| today (v2.0.0) | 67% | 47% |
| round 1 C | 48% | 29% |
| **blend, `tau = 0.75`** | 42% | 23% |
| round 2, `tau = 0.8` | 40% | 20% |
| round 2, `tau = 0` | 46% | 25% |

111 of them had played 20 matches by the end of 2024. Round 2's `tau = 0` recovers normally from an error of this size, so this does not measure the rarer, larger errors that made it fail.

### The blend's constants

`beta = 5`, starting `μ = 25`, starting `σ = 25/3`, `κ = 0.0001`, `tau = 0.75`, `λ = 1.7`, yearly growth 6 after 30 days, `E(z) = a (2Φ(bz) − 1)`, `V(z) = max(0.005, v0 + v1 z²)`, `p = Φ(γz)`. 15-point matches use the same curves.

| | a | b | v0 | v1 | γ | Points per `μ` |
|---|---:|---:|---:|---:|---:|---:|
| Singles | `0.7079144129954619` | `0.44108777007728805` | `0.07530880857157596` | `-0.0038374167984521683` | `0.861378487259771` | `28.442312624013926` |
| Doubles | `0.6786681431656778` | `0.3310513682596211` | `0.06317718274562809` | `-0.001826234437185698` | `0.6752667596584776` | `19.222149820088198` |

### Checks

- Round 1's config run through the round 3 code gives its published result, to within 2e-16.
- A separate Python version gives the same validation Log-Loss for all four locked rules, to within 0.00007.
- `judge-locked-rules` reports 0 scored matches today. `--check` confirms all four rules on 2021–2024.

### The 10 club matches in the local database

They are test data: the sample rows that the first version of the app shipped in `data/club_matches.csv` (commit `0e8d169`), removed in `6170c74`. The next import marked them as nullified. They have no rating history, and rounds 1 to 3 use USAB matches only, so they reached none of the results here. The counts in Section 2 include them: 77,124 of the 77,134 matches and 4,824 of the 4,829 players are real.

### Not tested

- The blend in the club simulation was run in a separate session, which reports that it passes the 50-point mark in every case. See SPEC Section 11.10.
- The inactivity settings, the starting `σ`, and values of `tau` between the grid's steps.
- 15-point curves of their own.

### Reproduce

```bash
cargo run --release --bin badminton-openskill -- tune-margin-round3
cargo run --release --bin badminton-openskill -- judge-locked-rules --check
```
