# Homebrew tap

`Formula/selagraph.rb` is the Homebrew formula for the prebuilt `selagraph`
command line. It is generated from the release asset digests by
`scripts/update-homebrew-formula.py`; do not edit it by hand.

## Install

```sh
brew tap selagraph/tap
brew install selagraph
```

## Release process

`.github/workflows/homebrew.yml` runs when a `selagraph-cli-v*` release is
published: it regenerates this formula with
`scripts/update-homebrew-formula.py --version <version> --release --wait 1800`
(the release event fires before the Release Binaries workflow finishes
uploading the archives, so the generator polls for the asset digests),
checks the Ruby syntax, and — with the `SELAGRAPH_CI_PAT_TOKEN` secret that
can write to `selagraph/homebrew-tap` — opens or updates a pull request in the
tap repository carrying `Formula/selagraph.rb`. The tap repository mirrors this
formula path (`Formula/selagraph.rb`). The committed formula is
regenerated for `0.0.21`; `selagraph/homebrew-tap` does not exist yet (owner
step).

Regenerate locally:

```sh
python3 scripts/update-homebrew-formula.py --version 0.0.21 --release \
  --out packaging/homebrew/Formula/selagraph.rb
ruby -c packaging/homebrew/Formula/selagraph.rb
```

Or from a `SHA256SUMS` file:

```sh
python3 scripts/update-homebrew-formula.py --version 0.0.21 \
  --checksums SHA256SUMS --out Formula/selagraph.rb
```

The formula covers macOS arm64/x86_64 and Linux arm64/x86_64; the releases
are the same six archives attached to `selagraph-cli-v<version>`.
