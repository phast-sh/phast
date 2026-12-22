# Changelog

## [0.1.3](https://github.com/phast-sh/phast/releases/tag/v0.1.3)

Released on 2026-12-22.

### Features

- Publish a Docker image to copy Phast into PHP images ([#44](https://github.com/phast-sh/phast/pull/44))
- Support inline aliases like "dev-develop as 5.0.0" in a requirement ([#53](https://github.com/phast-sh/phast/pull/53)), reported by @tormjens in [#37](https://github.com/phast-sh/phast/pull/37)

### Bug fixes

- Report packages installed without a checksum ([#48](https://github.com/phast-sh/phast/pull/48))
- Offer a vcs repository's tags newest first, before its branches ([#50](https://github.com/phast-sh/phast/pull/50))
- Report a dependency not offered by any registry, instead of dropping it ([#51](https://github.com/phast-sh/phast/pull/51))
- Require the branch for a dependency's inline alias ([#55](https://github.com/phast-sh/phast/pull/55)), reported by @tormjens in [#53](https://github.com/phast-sh/phast/pull/53)
- Honor every package's conflict rules, not only the root's ([#62](https://github.com/phast-sh/phast/pull/62), [#66](https://github.com/phast-sh/phast/pull/66)), reported by @rabin-io in [#57](https://github.com/phast-sh/phast/issues/57)
- Read `==`, `=` and `<>` in version constraints, so a project requiring `roave/security-advisories` resolves ([#66](https://github.com/phast-sh/phast/pull/66))

## [0.1.2](https://github.com/phast-sh/phast/releases/tag/v0.1.2)

Released on 2026-11-27.

### Bug fixes

- Bring a cold resolve back to v0.1.0 speed

## [0.1.1](https://github.com/phast-sh/phast/releases/tag/v0.1.1)

Released on 2026-11-25.

### Bug fixes

- Suggest `phast migrate` as well as `init` when phast.toml is missing ([#14](https://github.com/phast-sh/phast/pull/14))
- Hide the cursor only when stderr is a terminal, so pipes and CI logs get no escape codes ([#15](https://github.com/phast-sh/phast/pull/15))
- Don't fall through to a later registry when `minimum-package-age` holds back the owner's releases ([#16](https://github.com/phast-sh/phast/pull/16))
- Remove packages that left the lock from `vendor/` ([#18](https://github.com/phast-sh/phast/pull/18))
- Fetch each VCS commit's manifest once per resolve, not again on every pass ([#20](https://github.com/phast-sh/phast/pull/20))
- Resolve a package that lists itself under `replace/provide` ([#29](https://github.com/phast-sh/phast/pull/29)), reported by @TBillekens in [#26](https://github.com/phast-sh/phast/issues/26)
- Resolve virtual packages only after every real package is read ([#32](https://github.com/phast-sh/phast/pull/32)), reported by @TBillekens in [#27](https://github.com/phast-sh/phast/issues/27)
- Read map scripts, and run other scripts with `@name` ([#33](https://github.com/phast-sh/phast/pull/33)), reported by @craigrileyuk in [#31](https://github.com/phast-sh/phast/issues/31)
- Resolve `self.version` in registry package requirements ([#35](https://github.com/phast-sh/phast/pull/35)), reported by @PiahDoNeumann in [#22](https://github.com/phast-sh/phast/issues/22)
- Pass the project's data to PHP script callbacks ([#38](https://github.com/phast-sh/phast/pull/38)), reported by @pyrou in [#21](https://github.com/phast-sh/phast/issues/21)

## [0.1.0](https://github.com/phast-sh/phast/releases/tag/v0.1.0)

Released on 2026-11-03.

Initial public release (beta). See the [release notes](https://github.com/phast-sh/phast/releases/tag/v0.1.0) for details.
