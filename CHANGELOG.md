# Changelog

## [2.2.4](https://github.com/markovarghese/badminton-openskill/compare/v2.2.3...v2.2.4) (2027-01-02)


### Bug Fixes

* **sync:** count a match once when it is linked to a same-named player ([3cdd02f](https://github.com/markovarghese/badminton-openskill/commit/3cdd02fb1c23e99512bdd641cf7076c170be6ecb))
* **sync:** count a match once when it is linked to a same-named player ([7af6372](https://github.com/markovarghese/badminton-openskill/commit/7af63721ed7c9e5d8aa280cbfa0c3a42a1f7493a))
* **sync:** keep one copy of a same-name match through corrections and partial syncs ([d7f210f](https://github.com/markovarghese/badminton-openskill/commit/d7f210fed6942548acfced6f7cd331bd8b55309e))

## [2.2.3](https://github.com/markovarghese/badminton-openskill/compare/v2.2.2...v2.2.3) (2027-01-02)


### Bug Fixes

* **sync:** fetch profiles of players first seen as a partner or opponent ([641e419](https://github.com/markovarghese/badminton-openskill/commit/641e419757006d7376481a45ced6b03f724e626a))
* **sync:** fetch profiles of players first seen as a partner or opponent ([b73d68d](https://github.com/markovarghese/badminton-openskill/commit/b73d68dd74e89402a19d3dab873ea6a393663139))

## [2.2.2](https://github.com/markovarghese/badminton-openskill/compare/v2.2.1...v2.2.2) (2027-01-02)


### Bug Fixes

* **sync:** store the same genders and retired scores whatever the load order ([16a4dc8](https://github.com/markovarghese/badminton-openskill/commit/16a4dc853a9c0f9d9dad4e12614bad93032b7844))
* **sync:** store the same genders and retired scores whatever the load order ([f149128](https://github.com/markovarghese/badminton-openskill/commit/f149128725742354e08456c9897e590ff7d0c395))

## [2.2.1](https://github.com/markovarghese/badminton-openskill/compare/v2.2.0...v2.2.1) (2027-01-01)


### Bug Fixes

* **predict:** keep picked players and matching ratings when loads are slow or blocked ([ea94c2c](https://github.com/markovarghese/badminton-openskill/commit/ea94c2c7d5bfc4d94d70fa0be15b9b4cad5b23ae))
* **predict:** keep picked players and matching ratings when loads are slow or blocked ([89a10fc](https://github.com/markovarghese/badminton-openskill/commit/89a10fc0869b35f94552bf0f836d4645c7c5e8b1))
* **predict:** keep ratings with their players on a swap and card height steady on phones ([08a5205](https://github.com/markovarghese/badminton-openskill/commit/08a52055d66002101a51cfe6b913570f5db517cb))

## [2.2.0](https://github.com/markovarghese/badminton-openskill/compare/v2.1.2...v2.2.0) (2027-01-01)


### Features

* **api:** rate limit API requests per visitor ([7e5e297](https://github.com/markovarghese/badminton-openskill/commit/7e5e297fc51fa94c0712c9baf39c7b65b7b69402))
* **api:** rate limit API requests per visitor ([0484cf0](https://github.com/markovarghese/badminton-openskill/commit/0484cf052f7f47c61585c7c9b437eedcdf437d77))


### Bug Fixes

* **api:** tighten rate limit, count IPv6 by /64, show 429s on the predictor ([3e4e632](https://github.com/markovarghese/badminton-openskill/commit/3e4e632ff42b1b78873a1300a9761998584e9f95))
* **predict:** keep a shared matchup link intact when its players are rate limited ([9339775](https://github.com/markovarghese/badminton-openskill/commit/9339775d1daa019d75dc0293e77be9ad368d74ca))

## [2.1.2](https://github.com/markovarghese/badminton-openskill/compare/v2.1.1...v2.1.2) (2027-01-01)


### Bug Fixes

* **api:** stop exposing estimated birth years in player detail ([b2ab158](https://github.com/markovarghese/badminton-openskill/commit/b2ab1584bc221cce05d4299941b6e6accef37cd1))
* **api:** stop exposing estimated birth years in player detail ([2f063a2](https://github.com/markovarghese/badminton-openskill/commit/2f063a2d3a35160594c46e13eff2f9f706a1bbbf))

## [2.1.1](https://github.com/markovarghese/badminton-openskill/compare/v2.1.0...v2.1.1) (2027-01-01)


### Bug Fixes

* keep players in U11 until their history shows they have aged out ([78f8c68](https://github.com/markovarghese/badminton-openskill/commit/78f8c68e2665cff929aad2aab4001c1f95613242))
* keep players in U11 until their history shows they have aged out ([cad4535](https://github.com/markovarghese/badminton-openskill/commit/cad45351805fb14c7589bbdf8fd7a9040f4ff40b))

## [2.1.0](https://github.com/markovarghese/badminton-openskill/compare/v2.0.0...v2.1.0) (2027-01-01)


### Features

* explain on /predict when the lower-rated side is favored ([8858dc8](https://github.com/markovarghese/badminton-openskill/commit/8858dc845a0f2bf97922644fb6facbae015585d6))
* explain on /predict when the lower-rated side is favored ([06ac944](https://github.com/markovarghese/badminton-openskill/commit/06ac944e78edea49338db8ea897f0e6c2076aa43))

## [2.0.0](https://github.com/markovarghese/badminton-openskill/compare/v1.3.0...v2.0.0) (2027-01-01)


### ⚠ BREAKING CHANGES

* ratings are recomputed under a new model on first startup.

### Features

* add calendar-time sigma growth and joint tuning sweep ([97d13ab](https://github.com/markovarghese/badminton-openskill/commit/97d13ab3ebc4e54c4f1b3139d08918fb879ba316))
* adopt v2.0.0 rating config with calendar-time uncertainty ([7a38ca3](https://github.com/markovarghese/badminton-openskill/commit/7a38ca3bd38951423f3605542e33bf70d0cab49e))
* anchor live ratings to the latest rated match date ([b5698b3](https://github.com/markovarghese/badminton-openskill/commit/b5698b313ff16069902b82c74cf2f02e0f09470f))
* serve live daily ratings and show inactivity drift on charts ([d82b00e](https://github.com/markovarghese/badminton-openskill/commit/d82b00e2aa8b29b378acd195f8fa018a180d91d5))
* use US Central Time for age groups and expose as_of_date ([1272cc8](https://github.com/markovarghese/badminton-openskill/commit/1272cc89d14537ba514ed275d5fff173e608d958))


### Bug Fixes

* keep chart timeframes when a player was inactive throughout ([9f71798](https://github.com/markovarghese/badminton-openskill/commit/9f7179846bd3d4c3ab9780ad726b0c16940048f3))

## [1.3.0](https://github.com/markovarghese/badminton-openskill/compare/v1.2.1...v1.3.0) (2026-12-31)


### Features

* **ui:** add ShuttleSkill logo, README banner, and Why ShuttleSkill page with comic ([be40238](https://github.com/markovarghese/badminton-openskill/commit/be402381d3e430bf276d4b2197564d49ce9b3b6a))

## [1.2.1](https://github.com/markovarghese/badminton-openskill/compare/v1.2.0...v1.2.1) (2026-12-31)


### Bug Fixes

* **server:** compute age groups and facets dynamically from current UTC year ([521dc83](https://github.com/markovarghese/badminton-openskill/commit/521dc83d0619f38de1737f13277dd870edb23dbd))

## [1.2.0](https://github.com/markovarghese/badminton-openskill/compare/v1.1.0...v1.2.0) (2026-12-31)


### Features

* **ui:** switch player Rating History chart to time-scaled axis with timeframe filter ([3d7eb27](https://github.com/markovarghese/badminton-openskill/commit/3d7eb27d03d741fa2b0d593384a45cd0c5d8a014))

## [1.1.0](https://github.com/markovarghese/badminton-openskill/compare/v1.0.0...v1.1.0) (2026-12-31)


### Features

* **server:** add optional runtime Cloudflare Web Analytics beacon and CSP ([f4c003e](https://github.com/markovarghese/badminton-openskill/commit/f4c003e5512e01184e11906ddb6f438340eba899))

## [1.0.0](https://github.com/markovarghese/badminton-openskill/compare/v0.2.1...v1.0.0) (2026-12-30)


### Features

* **db:** add openskill_config_hash migration and automatic startup recompute ([83769b9](https://github.com/markovarghese/badminton-openskill/commit/83769b90f5c357ebfdbd15766103f82eddbceee2))
* **predict:** add calibrated Best-of-3 set/score projections and validation UI ([6483868](https://github.com/markovarghese/badminton-openskill/commit/64838689f1ebd1809f65d82e5fb027847a924edb))
* **ratings:** add tuning sweep, Elo baseline, and v1.0.0 tuned OpenSkill config ([15849d4](https://github.com/markovarghese/badminton-openskill/commit/15849d48d914077d1b6911b8987de25031126f2f))
* rebrand UI to ShuttleSkill and add shuttleskill.org Open Graph metadata ([c3bf9b8](https://github.com/markovarghese/badminton-openskill/commit/c3bf9b86e146cb1acf2d0e378098c07efa8bac11))
* **ui:** hide club ladders until club matches exist and clarify toggle wording ([69ced8a](https://github.com/markovarghese/badminton-openskill/commit/69ced8aed1079220d63972cfec7cca633a7fea22))


### Bug Fixes

* **core:** harden CSV/score validation, OpenSkill math, DB/sync safety, and clear sample CSVs ([6170c74](https://github.com/markovarghese/badminton-openskill/commit/6170c747f0c849e72b939bfc4f131228eb3e378b))
* **frontend:** fix PlayerDetail fetch loop, Predict rounding/a11y, and InfoTip/chart polish ([f7b0a28](https://github.com/markovarghese/badminton-openskill/commit/f7b0a280bb5d2ab7eb0ce28fc1a237aa28d690d3))
* **server:** fix SPA 200 status & middleware order, halve cache RAM, and harden Docker/CI/Bicep ([6ddf80e](https://github.com/markovarghese/badminton-openskill/commit/6ddf80e10b38b2d13bf356b8b99c727388207f3b))


### Miscellaneous Chores

* release 1.0.0 ([97631dc](https://github.com/markovarghese/badminton-openskill/commit/97631dc2108a0445058d478125886c90a6f3b168))

## [0.2.1](https://github.com/markovarghese/badminton-openskill/compare/v0.2.0...v0.2.1) (2026-12-30)


### Bug Fixes

* add OpenSkill attribution, project links, and Weng-Lin citation ([72003b1](https://github.com/markovarghese/badminton-openskill/commit/72003b167fee97ce036ecd75c06c538662492e60))
* **ci:** quote docker job if-expression containing colon ([cab1339](https://github.com/markovarghese/badminton-openskill/commit/cab1339fbc1058a1edef54e867b7c672600bd299))
* **frontend:** resolve predictor link bug, chart/tooltip issues, races, and a11y ([3e35573](https://github.com/markovarghese/badminton-openskill/commit/3e3557328fb3c492eb9b269f90ebba197e5563b6))
* harden reliability, 0.5Gi memory footprint, sync integrity, API perf, and CI/CD ([1952092](https://github.com/markovarghese/badminton-openskill/commit/19520921f4abffee07eefc4dceeb3e5d46f9f425))

## [0.2.0](https://github.com/markovarghese/badminton-openskill/compare/v0.1.0...v0.2.0) (2026-12-30)


### Features

* add plain-English rating clarity and Head-to-Head matchup analytics ([900c140](https://github.com/markovarghese/badminton-openskill/commit/900c140b12f21c5acc5783da12431caeca58307a))

## 0.1.0 (2026-12-30)


### Features

* implement Milestone 1 (v0.1.0) badminton-openskill application ([0e8d169](https://github.com/markovarghese/badminton-openskill/commit/0e8d16912fef05f849e924ad2fa8e4b24d6c6c9e))


### Bug Fixes

* configure release-please for Cargo workspace version inheritance ([c3e7370](https://github.com/markovarghese/badminton-openskill/commit/c3e73705bea4f4b3574506439d0aefe57f0d5573))
