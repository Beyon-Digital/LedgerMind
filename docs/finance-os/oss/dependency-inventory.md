# Dependency & license inventory

Generated: 2026-10-02 · base commit `85bca65` (`devin/r02-oss-docs` branched from `finance-os/integration`)

Supply-chain inventory for the LedgerMind monorepo, generated from the committed
lockfiles — not from hand-edited lists. License values are the license expressions
each dependency declares in its own manifest (`Cargo.toml` `license`/`license-file`,
npm `package.json` `license`), read from the locally vendored crate sources under
`~/.cargo/registry/src/` and the installed `node_modules/` tree (with registry
lookups only for optional platform packages not installed on this machine).

## Reproduction

No global tooling required — the generator is a Python 3 script:

```bash
# 1. Make sure every locked crate's manifest is vendored locally
cd apps/core && cargo fetch --locked
cd tests-container && cargo fetch --locked
cd ../../apps/desktop/src-tauri && cargo fetch --locked

# 2. Parse lockfiles + read license fields from vendored manifests /
#    node_modules/<pkg>/package.json (script in this commit's PR:
#    docs/finance-os/proposals/R02/evidence.md lists the exact steps)
python3 /tmp/oss-inv/inventory.py
```

Note: `cargo license` / `license-checker` were deliberately avoided (no global
tooling per R02 constraints); this report reads the same manifest fields those
tools aggregate. Optional platform-specific npm packages not installed on this
Linux machine (e.g. `@esbuild/win32-*`) were resolved against the npm registry.

## Summary

| Manifest | Third-party deps (unique `name@version`) | Workspace-internal | Predominant family |
|---|---|---|---|
| `apps/core/Cargo.lock` — Rust core service | 746 | 3 | 737 permissive |
| `apps/core/tests-container/Cargo.lock` — Docker-backed test crate | 711 | 4 | 702 permissive |
| `apps/desktop/src-tauri/Cargo.lock` — Tauri desktop shell | 429 | 1 | 422 permissive |
| `package-lock.json` — npm workspaces (all workspace packages) | 1227 | 10 | 1212 permissive |

`apps/core` and `tests-container` share most of their tree; the totals count each
lockfile independently. npm figures dedupe `name@version` pairs that appear under
multiple nested `node_modules/` paths in the lockfile (the lockfile has ~1,650
package entries resolving to the unique set below).

Workspace-internal packages/crates (our own `core`, `core-container-tests`,
`global-catalog-migration`, `tenant-template-migration`, `ledgermind-desktop`,
`@finops/*` — all unpublished and currently without a license field) are listed
separately and excluded from third-party counts.

## `apps/core/Cargo.lock` — Rust core service

**746 unique third-party dependencies.** License groups (canonicalized
expressions — `MIT/Apache-2.0`, `MIT OR Apache-2.0`, and `Apache-2.0 OR MIT`
are the same grant written differently):

| License expression | Count |
|---|---|
| `Apache-2.0 OR MIT` | 472 |
| `MIT` | 138 |
| `Apache-2.0` | 47 |
| `Unicode-3.0` | 18 |
| `MIT OR Unlicense` | 9 |
| `BSD-3-Clause` | 7 |
| `Apache-2.0 OR MIT OR Zlib` | 7 |
| `Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT` | 6 |
| `MPL-2.0` | 4 |
| `Zlib` | 4 |
| `(Apache-2.0 OR MIT) AND PostgreSQL` | 3 |
| `Apache-2.0 OR BSL-1.0 OR MIT` | 3 |
| `Apache-2.0 OR ISC OR MIT` | 3 |
| `CDLA-Permissive-2.0` | 3 |
| `ISC` | 3 |
| `Apache-2.0 OR BSD-2-Clause OR MIT` | 2 |
| `Apache-2.0 OR BSD-3-Clause` | 2 |
| `Apache-2.0 OR LGPL-2.1-or-later OR MIT` | 2 |
| `(Apache-2.0 OR MIT) AND BSD-3-Clause` | 1 |
| `(MIT OR Apache-2.0) AND Unicode-3.0` | 1 |
| `0BSD OR Apache-2.0 OR MIT` | 1 |
| `Apache-2.0 AND ISC` | 1 |
| `Apache-2.0 OR BSL-1.0` | 1 |
| `BSD-2-Clause` | 1 |
| `BSD-3-Clause AND MIT` | 1 |
| `BSD-3-Clause OR MIT` | 1 |
| `CC0-1.0` | 1 |
| `Apache-2.0 OR CC0-1.0 OR MIT-0` | 1 |
| `ISC AND (Apache-2.0 OR ISC)` | 1 |
| `ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0)` | 1 |
| `MIT AND BSD-3-Clause` | 1 |

<details><summary>Full package list by license (746 packages)</summary>

**`Apache-2.0 OR MIT`** (472):

`RustyXML@0.3.0`, `ahash@0.7.8`, `ahash@0.8.12`, `allocator-api2@0.2.21`, `android_system_properties@0.1.6`, `anstream@1.0.0`, `anstyle-parse@1.0.0`, `anstyle-query@1.1.5`, `anstyle-wincon@3.0.11`, `anstyle@1.0.14`, `anyhow@1.0.104`, `arc-swap@1.9.2`, `arrayvec@0.5.2`, `arrayvec@0.7.8`, `as-any@0.3.2`, `async-channel@1.9.0`, `async-channel@2.5.0`, `async-graphql-axum@7.2.1`, `async-graphql-derive@7.2.1`, `async-graphql-parser@7.2.1`, `async-graphql-value@7.2.1`, `async-graphql@7.2.1`, `async-io@2.6.0`, `async-lock@3.4.2`, `async-task@4.7.1`, `async-trait@0.1.92`, `asynk-strim@0.1.5`, `atomic-waker@1.1.2`, `autocfg@1.5.1`, `base64@0.13.1`, `base64@0.22.1`, `base64ct@1.8.3`, `bigdecimal@0.4.10`, `bit-set@0.8.0`, `bit-vec@0.8.0`, `bitflags@1.3.2`, `bitflags@2.13.1`, `block-buffer@0.10.4`, `block-buffer@0.12.1`, `bon-macros@3.7.0`, `bon@3.7.0`, `borsh@1.8.0`, `bumpalo@3.20.3`, `cc@1.4.4`, `cfg-if@1.0.4`, `chacha20@0.10.1`, `chrono@0.4.45`, `clap@4.6.6`, `clap_builder@4.6.6`, `clap_derive@4.6.4`, `clap_lex@1.1.0`, `cmake@0.1.58`, `cmov@0.5.4`, `colorchoice@1.0.5`, `concurrent-queue@2.5.0`, `const-oid@0.10.2`, `const-oid@0.9.6`, `const-random-macro@0.1.16`, `const-random@0.1.18`, `core-foundation-sys@0.8.7`, `core-foundation@0.10.1`, `core-foundation@0.9.4`, `core_affinity@0.8.3`, `cpufeatures@0.2.17`, `cpufeatures@0.3.0`, `crc-catalog@2.5.0`, `crc32fast@1.5.1`, `crc@3.4.0`, `crossbeam-deque@0.8.7`, `crossbeam-epoch@0.9.20`, `crossbeam-queue@0.3.13`, `crossbeam-utils@0.8.22`, `crypto-common@0.1.7`, `crypto-common@0.2.2`, `ctutils@0.4.2`, `der@0.7.10`, `deranged@0.5.8`, `derive_builder@0.20.2`, `derive_builder_core@0.20.2`, `derive_builder_macro@0.20.2`, `digest@0.10.7`, `digest@0.11.3`, `dirs-sys@0.5.0`, `dirs@6.0.0`, `displaydoc@0.2.7`, `downcast-rs@1.2.1`, `dyn-clone@1.0.20`, `either@1.18.0`, `encode_unicode@1.0.0`, `enum_dispatch@0.3.13`, `env_filter@2.0.0`, `env_logger@0.11.11`, `equivalent@1.0.2`, `errno@0.3.14`, `etcetera@0.11.0`, `etcetera@0.8.0`, `event-listener-strategy@0.5.4`, `event-listener@2.5.3`, `event-listener@5.4.2`, `eventsource-stream@0.2.3`, `fallible-iterator@0.2.0`, `fastrand@1.9.0`, `fastrand@2.5.0`, `fdeflate@0.3.7`, `filetime@0.2.29`, `find-msvc-tools@0.1.11`, `flate2@1.1.9`, `flume@0.11.1`, `fnv@1.0.7`, `foreign-types-shared@0.1.1`, `foreign-types@0.3.2`, `form_urlencoded@1.2.2`, `foyer-intrusive-collections@0.10.0-dev`, `fs4@0.13.1`, `futures-channel@0.3.34`, `futures-core@0.3.34`, `futures-executor@0.3.34`, `futures-intrusive@0.5.0`, `futures-io@0.3.34`, `futures-lite@1.13.0`, `futures-lite@2.6.1`, `futures-macro@0.3.34`, `futures-sink@0.3.34`, `futures-task@0.3.34`, `futures-timer@3.0.4`, `futures-util@0.3.34`, `futures@0.3.34`, `getrandom@0.1.16`, `getrandom@0.2.17`, `getrandom@0.3.4`, `getrandom@0.4.3`, `gif@0.14.2`, `glob@0.3.4`, `half@2.7.1`, `hashbrown@0.12.3`, `hashbrown@0.15.5`, `hashbrown@0.16.1`, `hashbrown@0.17.1`, `hashlink@0.10.0`, `hashlink@0.11.1`, `heck@0.4.1`, `heck@0.5.0`, `hermit-abi@0.5.2`, `hex@0.4.3`, `hkdf@0.12.4`, `hkdf@0.13.0`, `hmac@0.12.1`, `hmac@0.13.0`, `home@0.5.12`, `http-types@2.12.0`, `http@1.5.0`, `httparse@1.10.1`, `httpdate@1.0.3`, `hybrid-array@0.4.14`, `hyper-tls@0.6.0`, `iana-time-zone-haiku@0.1.2`, `iana-time-zone@0.1.65`, `iddqd@0.3.18`, `ident_case@1.0.1`, `idna@1.1.0`, `idna_adapter@1.2.2`, `image-webp@0.2.4`, `image@0.25.10`, `impls@1.0.3`, `indexmap@2.14.0`, `inherent@1.0.14`, `io-uring@0.7.14`, `ipnet@2.12.1`, `is_terminal_polyfill@1.70.2`, `itertools@0.14.0`, `itertools@0.15.0`, `itoa@1.0.18`, `jni-macros@0.22.4`, `jni-sys-macros@0.4.1`, `jni-sys@0.4.1`, `jni@0.22.4`, `jobserver@0.1.35`, `js-sys@0.3.104`, `kdam@0.6.4`, `lazy_static@1.5.0`, `lexical-core@1.0.6`, `lexical-parse-float@1.0.6`, `lexical-parse-integer@1.0.6`, `lexical-util@1.0.7`, `lexical-write-float@1.0.6`, `lexical-write-integer@1.0.6`, `libc@0.2.189`, `liblzma-sys@0.4.9`, `liblzma@0.4.8`, `lock_api@0.4.14`, `log@0.4.34`, `mac_address@1.1.8`, `md-5@0.10.6`, `md-5@0.11.0`, `mime@0.3.17`, `minimal-lexical@0.2.1`, `native-tls@0.2.18`, `num-bigint-dig@0.8.6`, `num-bigint@0.4.8`, `num-complex@0.4.6`, `num-conv@0.2.2`, `num-integer@0.1.47`, `num-iter@0.1.46`, `num-rational@0.4.2`, `num-traits@0.2.19`, `num@0.4.3`, `num_cpus@1.17.0`, `ocrs@0.13.1`, `once_cell@1.21.4`, `once_cell_polyfill@1.70.2`, `openssl-macros@0.1.1`, `openssl-probe@0.2.1`, `ouroboros@0.18.5`, `ouroboros_macro@0.18.5`, `panic-message@0.3.0`, `parking@2.2.1`, `parking_lot@0.12.5`, `parking_lot_core@0.9.12`, `paste@1.0.15`, `pem-rfc7468@0.7.0`, `percent-encoding@2.3.2`, `pest@2.9.0`, `pest_derive@2.9.0`, `pest_generator@2.9.0`, `pest_meta@2.9.0`, `pgvector@0.4.2`, `pin-project-internal@1.1.13`, `pin-project-lite@0.2.17`, `pin-project@1.1.13`, `pin-utils@0.1.0`, `pkcs1@0.7.5`, `pkcs8@0.10.2`, `pkg-config@0.3.34`, `plain@0.2.3`, `png@0.18.1`, `polling@3.11.0`, `portable-atomic@1.15.0`, `postgres-protocol@0.6.12`, `postgres-types@0.2.14`, `powerfmt@0.2.0`, `ppv-lite86@0.2.21`, `prettyplease@0.2.37`, `proc-macro-crate@3.5.0`, `proc-macro2-diagnostics@0.10.1`, `proc-macro2@1.0.107`, `proptest@1.11.0`, `psy-facet-core@0.1.1`, `psy-facet-macro-parse@0.1.1`, `psy-facet-macro-types@0.1.1`, `psy-facet-macros-impl@0.1.1`, `psy-facet-macros@0.1.1`, `psy-facet-path@0.1.1`, `psy-facet-reflect@0.1.1`, `psy-facet@0.1.1`, `quick-error@1.2.3`, `quick-error@2.0.1`, `quinn-proto@0.11.17`, `quinn-udp@0.5.15`, `quinn@0.11.11`, `quote@1.0.47`, `rand@0.10.2`, `rand@0.7.3`, `rand@0.8.7`, `rand@0.9.5`, `rand_chacha@0.2.2`, `rand_chacha@0.3.1`, `rand_chacha@0.9.0`, `rand_core@0.10.1`, `rand_core@0.5.1`, `rand_core@0.6.4`, `rand_core@0.9.5`, `rand_hc@0.2.0`, `rand_pcg@0.10.2`, `rand_xorshift@0.4.0`, `rand_xoshiro@0.6.0`, `rayon-core@1.13.0`, `rayon@1.12.0`, `ref-cast-impl@1.0.27`, `ref-cast@1.0.27`, `regex-automata@0.4.18`, `regex-lite@0.1.9`, `regex-syntax@0.8.11`, `regex@1.13.1`, `relative-path@1.9.3`, `reqwest-middleware@0.5.2`, `reqwest-retry@0.9.1`, `reqwest-tracing@0.7.1`, `reqwest@0.12.28`, `reqwest@0.13.4`, `retry-policies@0.5.2`, `rsa@0.9.10`, `rstest@0.25.0`, `rstest_macros@0.25.0`, `rten-base@0.26.0`, `rten-gemm@0.26.0`, `rten-imageproc@0.26.0`, `rten-model-file@0.26.0`, `rten-onnx@0.26.0`, `rten-parallel@0.26.0`, `rten-shape-inference@0.26.0`, `rten-simd@0.26.0`, `rten-tensor@0.26.0`, `rten-vecmath@0.26.0`, `rten@0.26.0`, `rustc-hash@2.1.3`, `rustc_version@0.4.1`, `rustls-pki-types@1.15.1`, `rustls-platform-verifier-android@0.1.1`, `rustls-platform-verifier@0.7.0`, `rustversion@1.0.23`, `rusty-fork@0.3.1`, `scopeguard@1.2.0`, `sea-orm-cli@1.1.20`, `sea-orm-macros@1.1.20`, `sea-orm-migration@1.1.20`, `sea-orm@1.1.20`, `sea-query-binder@0.7.0`, `sea-query-derive@0.4.3`, `sea-query@0.32.7`, `sea-schema-derive@0.3.0`, `sea-schema@0.16.2`, `secrecy@0.10.3`, `security-framework-sys@2.17.0`, `security-framework@3.7.0`, `semver@1.0.28`, `seq-macro@0.3.6`, `serde@1.0.229`, `serde_core@1.0.229`, `serde_derive@1.0.229`, `serde_derive_internals@0.30.0`, `serde_json@1.0.151`, `serde_path_to_error@0.1.20`, `serde_qs@0.8.5`, `serde_spanned@1.1.1`, `serde_urlencoded@0.7.1`, `serde_yaml@0.9.34+deprecated`, `sha1@0.10.7`, `sha2@0.10.9`, `sha2@0.11.0`, `shlex@2.0.1`, `signal-hook-registry@1.4.8`, `signature@2.2.0`, `simd_cesu8@1.2.0`, `simdutf8@0.1.5`, `smallvec@1.15.2`, `smallvec@2.0.0-alpha.12`, `socket2@0.6.5`, `socks@0.3.4`, `spki@0.7.3`, `sqlx-core@0.8.6`, `sqlx-core@0.9.0`, `sqlx-macros-core@0.8.6`, `sqlx-macros-core@0.9.0`, `sqlx-macros@0.8.6`, `sqlx-macros@0.9.0`, `sqlx-mysql@0.8.6`, `sqlx-postgres@0.8.6`, `sqlx-postgres@0.9.0`, `sqlx-sqlite@0.8.6`, `sqlx@0.8.6`, `sqlx@0.9.0`, `stable_deref_trait@1.2.1`, `static_assertions@1.1.0`, `static_assertions_next@1.1.2`, `stringprep@0.1.5`, `syn@1.0.109`, `syn@2.0.119`, `syn@3.0.4`, `system-configuration-sys@0.6.0`, `system-configuration@0.7.0`, `tar@0.4.46`, `target-triple@1.0.1`, `tempfile@3.27.0`, `terminal_size@0.4.4`, `test-log-core@0.2.21`, `test-log-macros@0.2.21`, `test-log@0.2.21`, `thiserror-impl@1.0.69`, `thiserror-impl@2.0.20`, `thiserror@1.0.69`, `thiserror@2.0.20`, `thread_local@1.1.10`, `time-core@0.1.9`, `time-macros@0.2.32`, `time@0.3.55`, `tokio-rustls@0.26.4`, `toml@0.9.12+spec-1.1.0`, `toml_datetime@0.7.5+spec-1.1.0`, `toml_datetime@1.1.1+spec-1.1.0`, `toml_edit@0.25.13+spec-1.1.0`, `toml_parser@1.1.3+spec-1.1.0`, `toml_writer@1.1.2+spec-1.1.0`, `tungstenite@0.29.0`, `type-safe-id@0.3.2`, `typed-path@0.12.3`, `typeid@1.0.3`, `typenum@1.20.1`, `ucd-trie@0.1.7`, `unarray@0.1.4`, `unicase@2.9.0`, `unicode-bidi@0.3.18`, `unicode-normalization@0.1.25`, `unicode-properties@0.1.4`, `unicode-segmentation@1.13.3`, `unicode-width@0.2.2`, `unicode-xid@0.2.6`, `unsynn@0.3.0`, `ureq@2.12.1`, `url@2.5.8`, `utf8_iter@1.0.4`, `utf8parse@0.2.2`, `uuid@1.25.0`, `vcpkg@0.2.15`, `version_check@0.9.5`, `wait-timeout@0.2.1`, `waker-fn@1.2.0`, `wasm-bindgen-futures@0.4.77`, `wasm-bindgen-macro-support@0.2.127`, `wasm-bindgen-macro@0.2.127`, `wasm-bindgen-shared@0.2.127`, `wasm-bindgen@0.2.127`, `wasm-streams@0.4.2`, `wasm-streams@0.5.0`, `web-sys@0.3.104`, `web-time@1.1.0`, `weezl@0.1.12`, `winapi-i686-pc-windows-gnu@0.4.0`, `winapi-x86_64-pc-windows-gnu@0.4.0`, `winapi@0.3.9`, `windows-core@0.62.2`, `windows-implement@0.60.2`, `windows-interface@0.59.3`, `windows-link@0.2.1`, `windows-registry@0.6.1`, `windows-result@0.4.1`, `windows-strings@0.5.1`, `windows-sys@0.48.0`, `windows-sys@0.52.0`, `windows-sys@0.59.0`, `windows-sys@0.60.2`, `windows-sys@0.61.2`, `windows-targets@0.48.5`, `windows-targets@0.52.6`, `windows-targets@0.53.5`, `windows_aarch64_gnullvm@0.48.5`, `windows_aarch64_gnullvm@0.52.6`, `windows_aarch64_gnullvm@0.53.1`, `windows_aarch64_msvc@0.48.5`, `windows_aarch64_msvc@0.52.6`, `windows_aarch64_msvc@0.53.1`, `windows_i686_gnu@0.48.5`, `windows_i686_gnu@0.52.6`, `windows_i686_gnu@0.53.1`, `windows_i686_gnullvm@0.52.6`, `windows_i686_gnullvm@0.53.1`, `windows_i686_msvc@0.48.5`, `windows_i686_msvc@0.52.6`, `windows_i686_msvc@0.53.1`, `windows_x86_64_gnu@0.48.5`, `windows_x86_64_gnu@0.52.6`, `windows_x86_64_gnu@0.53.1`, `windows_x86_64_gnullvm@0.48.5`, `windows_x86_64_gnullvm@0.52.6`, `windows_x86_64_gnullvm@0.53.1`, `windows_x86_64_msvc@0.48.5`, `windows_x86_64_msvc@0.52.6`, `windows_x86_64_msvc@0.53.1`, `xattr@1.6.1`, `yansi@1.0.1`, `zeroize@1.9.0`, `zstd-safe@7.2.4`, `zstd-sys@2.0.16+zstd.1.5.7`

**`MIT`** (138):

`aliasable@0.1.3`, `async-stream-impl@0.3.6`, `async-stream@0.3.6`, `atoi@2.0.0`, `axum-core@0.5.6`, `axum@0.8.9`, `azure_core@0.21.0`, `azure_storage@0.21.0`, `azure_storage_blobs@0.21.0`, `azure_svc_blobstorage@0.21.0`, `bincode@1.3.3`, `bitvec@1.1.1`, `bytecheck@0.6.12`, `bytecheck_derive@0.6.12`, `bytes@1.12.1`, `cfg_aliases@0.2.2`, `color_quant@1.1.0`, `combine@4.6.7`, `console@0.15.11`, `const-fnv1a-hash@1.1.0`, `convert_case@0.6.0`, `crunchy@0.2.4`, `darling@0.14.4`, `darling@0.20.11`, `darling@0.21.3`, `darling@0.23.0`, `darling_core@0.14.4`, `darling_core@0.20.11`, `darling_core@0.21.3`, `darling_core@0.23.0`, `darling_macro@0.14.4`, `darling_macro@0.20.11`, `darling_macro@0.21.3`, `darling_macro@0.23.0`, `data-encoding@2.11.1`, `derive_more-impl@2.1.1`, `derive_more@2.1.1`, `dotenvy@0.15.7`, `fastant@0.1.11`, `fax@0.2.7`, `fs_extra@1.3.0`, `funty@2.0.0`, `generic-array@0.14.7`, `h2@0.4.18`, `handlebars@6.4.4`, `http-body-util@0.1.5`, `http-body@1.1.0`, `hyper-util@0.1.20`, `hyper@1.11.0`, `indicatif@0.17.11`, `infer@0.2.3`, `integer-encoding@3.0.4`, `jsonwebtoken@9.3.1`, `libm@0.2.16`, `libredox@0.1.20`, `libsqlite3-sys@0.30.1`, `lz4-sys@1.11.1+lz4-1.10.0`, `lz4@1.28.1`, `lz4_flex@0.11.6`, `matchers@0.2.0`, `memoffset@0.9.1`, `mime_guess@2.0.5`, `mio@1.2.2`, `multer@3.1.0`, `mutants@0.0.3`, `naive-timer@0.2.0`, `nanoid@0.4.0`, `nix@0.29.0`, `nom@7.1.3`, `nu-ansi-term@0.50.3`, `number_prefix@0.4.0`, `openssl-sys@0.9.117`, `ordered-float@2.10.1`, `ordered-float@4.6.0`, `ordered-float@5.5.0`, `pem@3.0.6`, `pretty@0.12.5`, `ptr_meta@0.1.4`, `ptr_meta_derive@0.1.4`, `quick-xml@0.31.0`, `quick-xml@0.41.0`, `radium@0.7.0`, `redox_syscall@0.5.18`, `redox_syscall@0.9.3`, `redox_users@0.5.2`, `rend@0.4.2`, `rig-core@0.31.0`, `rkyv@0.7.46`, `rkyv_derive@0.7.46`, `rust_decimal@1.42.1`, `schannel@0.1.29`, `schemars@1.2.2`, `schemars_derive@1.2.2`, `sea-bae@0.2.2`, `seahash@4.1.0`, `sharded-slab@0.1.7`, `simd-adler32@0.3.10`, `slab@0.4.12`, `spin@0.9.9`, `strsim@0.10.0`, `strsim@0.11.1`, `strum@0.26.3`, `strum@0.27.2`, `strum_macros@0.26.4`, `strum_macros@0.27.2`, `synstructure@0.13.2`, `tap@1.0.1`, `tiff@0.11.3`, `tokio-macros@2.7.2`, `tokio-native-tls@0.3.1`, `tokio-stream@0.1.19`, `tokio-tungstenite@0.29.0`, `tokio-util@0.7.19`, `tokio@1.53.1`, `toon@0.1.2`, `tower-http@0.6.11`, `tower-layer@0.3.3`, `tower-service@0.3.3`, `tower@0.5.3`, `tracing-attributes@0.1.31`, `tracing-core@0.1.36`, `tracing-futures@0.2.5`, `tracing-log@0.2.0`, `tracing-subscriber@0.3.23`, `tracing@0.1.44`, `try-lock@0.2.5`, `twox-hash@2.1.3`, `typed-arena@2.0.2`, `unsafe-libyaml@0.2.11`, `valuable@0.1.1`, `want@0.3.1`, `wasmtimer@0.4.3`, `winnow@0.7.15`, `winnow@1.0.4`, `wyz@0.5.1`, `zip@8.6.0`, `zmij@1.0.23`, `zstd@0.13.3`

**`Apache-2.0`** (47):

`arrow-arith@56.2.1`, `arrow-array@56.2.1`, `arrow-buffer@56.2.1`, `arrow-cast@56.2.1`, `arrow-csv@56.2.1`, `arrow-data@56.2.1`, `arrow-ipc@56.2.1`, `arrow-json@56.2.1`, `arrow-ord@56.2.1`, `arrow-row@56.2.1`, `arrow-schema@56.2.1`, `arrow-select@56.2.1`, `arrow-string@56.2.1`, `arrow@56.2.1`, `bamltype-derive@0.1.1`, `bamltype@0.1.1`, `borsh-derive@1.8.0`, `cmsketch@0.2.4`, `dsir-macros@0.1.1`, `dsir@0.1.1`, `flatbuffers@24.12.23`, `flatbuffers@25.12.19`, `foyer-common@0.20.1`, `foyer-memory@0.20.1`, `foyer-storage@0.20.1`, `foyer@0.20.1`, `hf-hub@0.4.3`, `madsim-macros@0.2.12`, `madsim-tokio@0.2.30`, `madsim@0.2.34`, `memo-map@0.3.3`, `minijinja@2.24.0`, `mixtrics@0.2.5`, `num-modular@0.6.5`, `num-order@1.2.0`, `openssl@0.10.81`, `parquet@56.2.1`, `psy-baml-ids@0.1.1`, `psy-baml-types@0.1.1`, `psy-bstd@0.1.1`, `psy-internal-baml-diagnostics@0.1.1`, `psy-internal-baml-jinja@0.1.1`, `psy-jsonish@0.1.1`, `small_ctor@0.1.2`, `sync_wrapper@1.0.2`, `thrift@0.17.0`, `zopfli@0.8.3`

**`Unicode-3.0`** (18):

`icu_collections@2.3.0`, `icu_locale_core@2.3.0`, `icu_normalizer@2.3.0`, `icu_normalizer_data@2.3.0`, `icu_properties@2.3.0`, `icu_properties_data@2.3.0`, `icu_provider@2.3.1`, `litemap@0.8.3`, `potential_utf@0.1.6`, `tinystr@0.8.4`, `writeable@0.6.4`, `yoke-derive@0.8.2`, `yoke@0.8.3`, `zerofrom-derive@0.1.7`, `zerofrom@0.1.8`, `zerotrie@0.2.5`, `zerovec-derive@0.11.6`, `zerovec@0.11.8`

**`MIT OR Unlicense`** (9):

`aho-corasick@1.1.5`, `byteorder-lite@0.1.0`, `byteorder@1.5.0`, `csv-core@0.1.13`, `csv@1.4.0`, `memchr@2.8.3`, `same-file@1.0.6`, `walkdir@2.5.0`, `winapi-util@0.1.11`

**`BSD-3-Clause`** (7):

`alloc-no-stdlib@2.0.4`, `alloc-stdlib@0.2.4`, `instant@0.1.13`, `redis@0.32.7`, `sha1_smol@1.0.1`, `snap@1.1.2`, `subtle@2.6.1`

**`Apache-2.0 OR MIT OR Zlib`** (7):

`bytemuck@1.25.2`, `lru-slab@0.1.2`, `miniz_oxide@0.8.9`, `tinyvec@1.12.0`, `tinyvec_macros@0.1.1`, `zune-core@0.5.3`, `zune-jpeg@0.5.15`

**`Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT`** (6):

`linux-raw-sys@0.12.1`, `rustix@1.1.4`, `wasi@0.11.1+wasi-snapshot-preview1`, `wasi@0.9.0+wasi-snapshot-preview1`, `wasip2@1.0.4+wasi-0.2.12`, `wit-bindgen@0.57.1`

**`MPL-2.0`** (4):

`ascii_utils@0.9.3`, `colored@2.2.0`, `fast_chemail@0.9.6`, `option-ext@0.2.0`

**`Zlib`** (4):

`foldhash@0.1.5`, `foldhash@0.2.0`, `nanorand@0.7.0`, `zlib-rs@0.6.7`

**`(Apache-2.0 OR MIT) AND PostgreSQL`** (3):

`postgresql_archive@0.21.0`, `postgresql_commands@0.21.0`, `postgresql_embedded@0.21.0`

**`Apache-2.0 OR BSL-1.0 OR MIT`** (3):

`wasite@0.1.0`, `whoami@1.6.1`, `whoami@2.1.3`

**`Apache-2.0 OR ISC OR MIT`** (3):

`hyper-rustls@0.27.9`, `rustls-native-certs@0.8.4`, `rustls@0.23.43`

**`CDLA-Permissive-2.0`** (3):

`webpki-root-certs@1.0.9`, `webpki-roots@0.26.11`, `webpki-roots@1.0.9`

**`ISC`** (3):

`rustls-webpki@0.103.15`, `simple_asn1@0.6.4`, `untrusted@0.9.0`

**`Apache-2.0 OR BSD-2-Clause OR MIT`** (2):

`zerocopy-derive@0.8.56`, `zerocopy@0.8.56`

**`Apache-2.0 OR BSD-3-Clause`** (2):

`moxcms@0.8.1`, `pxfm@0.1.30`

**`Apache-2.0 OR LGPL-2.1-or-later OR MIT`** (2):

`r-efi@5.3.0`, `r-efi@6.0.0`

**`(Apache-2.0 OR MIT) AND BSD-3-Clause`** (1):

`encoding_rs@0.8.35`

**`(MIT OR Apache-2.0) AND Unicode-3.0`** (1):

`unicode-ident@1.0.24`

**`0BSD OR Apache-2.0 OR MIT`** (1):

`adler2@2.0.1`

**`Apache-2.0 AND ISC`** (1):

`ring@0.17.14`

**`Apache-2.0 OR BSL-1.0`** (1):

`ryu@1.0.23`

**`BSD-2-Clause`** (1):

`Inflector@0.11.4`

**`BSD-3-Clause AND MIT`** (1):

`brotli@8.0.4`

**`BSD-3-Clause OR MIT`** (1):

`brotli-decompressor@5.0.3`

**`CC0-1.0`** (1):

`tiny-keccak@2.0.2`

**`Apache-2.0 OR CC0-1.0 OR MIT-0`** (1):

`dunce@1.0.5`

**`ISC AND (Apache-2.0 OR ISC)`** (1):

`aws-lc-rs@1.18.0`

**`ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0)`** (1):

`aws-lc-sys@0.44.0`

**`MIT AND BSD-3-Clause`** (1):

`matchit@0.8.4`

</details>

## `apps/core/tests-container/Cargo.lock` — Docker-backed test crate

**711 unique third-party dependencies.** License groups (canonicalized
expressions — `MIT/Apache-2.0`, `MIT OR Apache-2.0`, and `Apache-2.0 OR MIT`
are the same grant written differently):

| License expression | Count |
|---|---|
| `Apache-2.0 OR MIT` | 442 |
| `MIT` | 136 |
| `Apache-2.0` | 48 |
| `Unicode-3.0` | 18 |
| `MIT OR Unlicense` | 13 |
| `BSD-3-Clause` | 7 |
| `Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT` | 6 |
| `Apache-2.0 OR ISC OR MIT` | 4 |
| `Apache-2.0 OR MIT OR Zlib` | 4 |
| `MPL-2.0` | 4 |
| `Zlib` | 4 |
| `CDLA-Permissive-2.0` | 3 |
| `ISC` | 3 |
| `Apache-2.0 OR BSL-1.0 OR MIT` | 2 |
| `Apache-2.0 OR BSD-2-Clause OR MIT` | 2 |
| `Apache-2.0 OR LGPL-2.1-or-later OR MIT` | 2 |
| `(Apache-2.0 OR MIT) AND BSD-3-Clause` | 1 |
| `(MIT OR Apache-2.0) AND Unicode-3.0` | 1 |
| `0BSD OR Apache-2.0 OR MIT` | 1 |
| `Apache-2.0 AND ISC` | 1 |
| `Apache-2.0 OR BSL-1.0` | 1 |
| `BSD-2-Clause` | 1 |
| `BSD-3-Clause AND MIT` | 1 |
| `BSD-3-Clause OR MIT` | 1 |
| `CC0-1.0` | 1 |
| `Apache-2.0 OR CC0-1.0 OR MIT-0` | 1 |
| `ISC AND (Apache-2.0 OR ISC)` | 1 |
| `ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0)` | 1 |
| `MIT AND BSD-3-Clause` | 1 |

<details><summary>Full package list by license (711 packages)</summary>

**`Apache-2.0 OR MIT`** (442):

`RustyXML@0.3.0`, `ahash@0.7.8`, `ahash@0.8.12`, `allocator-api2@0.2.21`, `android_system_properties@0.1.6`, `anstream@1.0.0`, `anstyle-parse@1.0.0`, `anstyle-query@1.1.5`, `anstyle-wincon@3.0.11`, `anstyle@1.0.14`, `anyhow@1.0.104`, `arc-swap@1.9.2`, `arrayvec@0.5.2`, `arrayvec@0.7.8`, `as-any@0.3.2`, `async-channel@1.9.0`, `async-channel@2.5.0`, `async-graphql-axum@7.2.1`, `async-graphql-derive@7.2.1`, `async-graphql-parser@7.2.1`, `async-graphql-value@7.2.1`, `async-graphql@7.2.1`, `async-io@2.6.0`, `async-lock@3.4.2`, `async-task@4.7.1`, `async-trait@0.1.92`, `asynk-strim@0.1.5`, `atomic-waker@1.1.2`, `autocfg@1.5.1`, `base64@0.13.1`, `base64@0.22.1`, `base64ct@1.8.3`, `bigdecimal@0.4.10`, `bitflags@1.3.2`, `bitflags@2.13.1`, `block-buffer@0.10.4`, `block-buffer@0.12.1`, `bon-macros@3.7.0`, `bon@3.7.0`, `borsh@1.8.0`, `bs58@0.5.1`, `bumpalo@3.20.3`, `cc@1.4.4`, `cfg-if@1.0.4`, `chacha20@0.10.1`, `chrono@0.4.45`, `clap@4.6.6`, `clap_builder@4.6.6`, `clap_derive@4.6.4`, `clap_lex@1.1.0`, `cmake@0.1.58`, `cmov@0.5.4`, `colorchoice@1.0.5`, `concurrent-queue@2.5.0`, `const-oid@0.10.2`, `const-oid@0.9.6`, `const-random-macro@0.1.16`, `const-random@0.1.18`, `core-foundation-sys@0.8.7`, `core-foundation@0.10.1`, `core-foundation@0.9.4`, `core_affinity@0.8.3`, `cpufeatures@0.2.17`, `cpufeatures@0.3.0`, `crc-catalog@2.5.0`, `crc32fast@1.5.1`, `crc@3.4.0`, `crossbeam-deque@0.8.7`, `crossbeam-epoch@0.9.20`, `crossbeam-queue@0.3.13`, `crossbeam-utils@0.8.22`, `crypto-common@0.1.7`, `crypto-common@0.2.2`, `ctutils@0.4.2`, `defmt-macros@1.1.1`, `defmt-parser@1.0.0`, `defmt@1.1.1`, `der@0.7.10`, `deranged@0.5.8`, `derive_builder@0.20.2`, `derive_builder_core@0.20.2`, `derive_builder_macro@0.20.2`, `digest@0.10.7`, `digest@0.11.3`, `dirs-sys@0.5.0`, `dirs@6.0.0`, `displaydoc@0.2.7`, `docker_credential@1.4.0`, `downcast-rs@1.2.1`, `dyn-clone@1.0.20`, `either@1.18.0`, `encode_unicode@1.0.0`, `enum_dispatch@0.3.13`, `env_filter@2.0.0`, `env_logger@0.11.11`, `equivalent@1.0.2`, `errno@0.3.14`, `etcetera@0.10.0`, `etcetera@0.8.0`, `event-listener-strategy@0.5.4`, `event-listener@2.5.3`, `event-listener@5.4.2`, `eventsource-stream@0.2.3`, `fallible-iterator@0.2.0`, `fastrand@1.9.0`, `fastrand@2.5.0`, `filetime@0.2.29`, `find-msvc-tools@0.1.11`, `flate2@1.1.9`, `flume@0.11.1`, `fnv@1.0.7`, `foreign-types-shared@0.1.1`, `foreign-types@0.3.2`, `form_urlencoded@1.2.2`, `foyer-intrusive-collections@0.10.0-dev`, `fs4@0.13.1`, `futures-channel@0.3.34`, `futures-core@0.3.34`, `futures-executor@0.3.34`, `futures-intrusive@0.5.0`, `futures-io@0.3.34`, `futures-lite@1.13.0`, `futures-lite@2.6.1`, `futures-macro@0.3.34`, `futures-sink@0.3.34`, `futures-task@0.3.34`, `futures-timer@3.0.4`, `futures-util@0.3.34`, `futures@0.3.34`, `getrandom@0.1.16`, `getrandom@0.2.17`, `getrandom@0.3.4`, `getrandom@0.4.3`, `glob@0.3.4`, `half@2.7.1`, `hashbrown@0.12.3`, `hashbrown@0.15.5`, `hashbrown@0.16.1`, `hashbrown@0.17.1`, `hashlink@0.10.0`, `heck@0.4.1`, `heck@0.5.0`, `hermit-abi@0.5.2`, `hex@0.4.3`, `hkdf@0.12.4`, `hmac@0.12.1`, `hmac@0.13.0`, `home@0.5.12`, `http-types@2.12.0`, `http@1.5.0`, `httparse@1.10.1`, `httpdate@1.0.3`, `hybrid-array@0.4.14`, `hyper-tls@0.6.0`, `iana-time-zone-haiku@0.1.2`, `iana-time-zone@0.1.65`, `iddqd@0.3.18`, `ident_case@1.0.1`, `idna@1.1.0`, `idna_adapter@1.2.2`, `impls@1.0.3`, `indexmap@1.9.3`, `indexmap@2.14.0`, `inherent@1.0.14`, `io-uring@0.7.14`, `ipnet@2.12.1`, `is_terminal_polyfill@1.70.2`, `itertools@0.14.0`, `itertools@0.15.0`, `itoa@1.0.18`, `jni-macros@0.22.4`, `jni-sys-macros@0.4.1`, `jni-sys@0.4.1`, `jni@0.22.4`, `jobserver@0.1.35`, `js-sys@0.3.104`, `kdam@0.6.4`, `lazy_static@1.5.0`, `lexical-core@1.0.6`, `lexical-parse-float@1.0.6`, `lexical-parse-integer@1.0.6`, `lexical-util@1.0.7`, `lexical-write-float@1.0.6`, `lexical-write-integer@1.0.6`, `libc@0.2.189`, `lock_api@0.4.14`, `log@0.4.34`, `mac_address@1.1.8`, `md-5@0.10.6`, `md-5@0.11.0`, `mime@0.3.17`, `minimal-lexical@0.2.1`, `native-tls@0.2.18`, `num-bigint-dig@0.8.6`, `num-bigint@0.4.8`, `num-complex@0.4.6`, `num-conv@0.2.2`, `num-integer@0.1.47`, `num-iter@0.1.46`, `num-rational@0.4.2`, `num-traits@0.2.19`, `num@0.4.3`, `num_cpus@1.17.0`, `once_cell@1.21.4`, `once_cell_polyfill@1.70.2`, `openssl-macros@0.1.1`, `openssl-probe@0.2.1`, `ouroboros@0.18.5`, `ouroboros_macro@0.18.5`, `panic-message@0.3.0`, `parking@2.2.1`, `parking_lot@0.12.5`, `parking_lot_core@0.9.12`, `parse-display-derive@0.9.1`, `parse-display@0.9.1`, `paste@1.0.15`, `pem-rfc7468@0.7.0`, `percent-encoding@2.3.2`, `pest@2.9.0`, `pest_derive@2.9.0`, `pest_generator@2.9.0`, `pest_meta@2.9.0`, `pgvector@0.4.2`, `pin-project-internal@1.1.13`, `pin-project-lite@0.2.17`, `pin-project@1.1.13`, `pkcs1@0.7.5`, `pkcs8@0.10.2`, `pkg-config@0.3.34`, `plain@0.2.3`, `polling@3.11.0`, `portable-atomic-util@0.2.7`, `portable-atomic@1.15.0`, `postgres-protocol@0.6.12`, `postgres-types@0.2.14`, `powerfmt@0.2.0`, `ppv-lite86@0.2.21`, `prettyplease@0.2.37`, `proc-macro-crate@3.5.0`, `proc-macro2-diagnostics@0.10.1`, `proc-macro2@1.0.107`, `psy-facet-core@0.1.1`, `psy-facet-macro-parse@0.1.1`, `psy-facet-macro-types@0.1.1`, `psy-facet-macros-impl@0.1.1`, `psy-facet-macros@0.1.1`, `psy-facet-path@0.1.1`, `psy-facet-reflect@0.1.1`, `psy-facet@0.1.1`, `quinn-proto@0.11.17`, `quinn-udp@0.5.15`, `quinn@0.11.11`, `quote@1.0.47`, `rand@0.10.2`, `rand@0.7.3`, `rand@0.8.7`, `rand@0.9.5`, `rand_chacha@0.2.2`, `rand_chacha@0.3.1`, `rand_chacha@0.9.0`, `rand_core@0.10.1`, `rand_core@0.5.1`, `rand_core@0.6.4`, `rand_core@0.9.5`, `rand_hc@0.2.0`, `rand_pcg@0.10.2`, `rand_xoshiro@0.6.0`, `rayon-core@1.13.0`, `rayon@1.12.0`, `ref-cast-impl@1.0.27`, `ref-cast@1.0.27`, `regex-automata@0.4.18`, `regex-syntax@0.8.11`, `regex@1.13.1`, `relative-path@1.9.3`, `reqwest@0.12.28`, `reqwest@0.13.4`, `rsa@0.9.10`, `rstest@0.25.0`, `rstest_macros@0.25.0`, `rustc-hash@2.1.3`, `rustc_version@0.4.1`, `rustls-pki-types@1.15.1`, `rustls-platform-verifier-android@0.1.1`, `rustls-platform-verifier@0.7.0`, `rustversion@1.0.23`, `scopeguard@1.2.0`, `sea-orm-cli@1.1.20`, `sea-orm-macros@1.1.20`, `sea-orm-migration@1.1.20`, `sea-orm@1.1.20`, `sea-query-binder@0.7.0`, `sea-query-derive@0.4.3`, `sea-query@0.32.7`, `sea-schema-derive@0.3.0`, `sea-schema@0.16.2`, `secrecy@0.10.3`, `security-framework-sys@2.17.0`, `security-framework@3.7.0`, `semver@1.0.28`, `seq-macro@0.3.6`, `serde@1.0.229`, `serde_core@1.0.229`, `serde_derive@1.0.229`, `serde_derive_internals@0.30.0`, `serde_json@1.0.151`, `serde_path_to_error@0.1.20`, `serde_qs@0.8.5`, `serde_repr@0.1.21`, `serde_spanned@1.1.1`, `serde_urlencoded@0.7.1`, `serde_with@3.22.0`, `serde_with_macros@3.22.0`, `serde_yaml@0.9.34+deprecated`, `sha1@0.10.7`, `sha2@0.10.9`, `sha2@0.11.0`, `shlex@2.0.1`, `signal-hook-registry@1.4.8`, `signature@2.2.0`, `simd_cesu8@1.2.0`, `simdutf8@0.1.5`, `smallvec@1.15.2`, `smallvec@2.0.0-alpha.12`, `socket2@0.6.5`, `socks@0.3.4`, `spki@0.7.3`, `sqlx-core@0.8.6`, `sqlx-macros-core@0.8.6`, `sqlx-macros@0.8.6`, `sqlx-mysql@0.8.6`, `sqlx-postgres@0.8.6`, `sqlx-sqlite@0.8.6`, `sqlx@0.8.6`, `stable_deref_trait@1.2.1`, `static_assertions@1.1.0`, `static_assertions_next@1.1.2`, `stringprep@0.1.5`, `structmeta-derive@0.3.0`, `structmeta@0.3.0`, `syn@1.0.109`, `syn@2.0.119`, `syn@3.0.4`, `system-configuration-sys@0.6.0`, `system-configuration@0.7.0`, `tempfile@3.27.0`, `terminal_size@0.4.4`, `test-log-core@0.2.21`, `test-log-macros@0.2.21`, `test-log@0.2.21`, `testcontainers@0.24.0`, `thiserror-impl@1.0.69`, `thiserror-impl@2.0.20`, `thiserror@1.0.69`, `thiserror@2.0.20`, `thread_local@1.1.10`, `time-core@0.1.9`, `time-macros@0.2.32`, `time@0.3.55`, `tokio-rustls@0.26.4`, `tokio-tar@0.3.1`, `toml@0.9.12+spec-1.1.0`, `toml_datetime@0.7.5+spec-1.1.0`, `toml_datetime@1.1.1+spec-1.1.0`, `toml_edit@0.25.13+spec-1.1.0`, `toml_parser@1.1.3+spec-1.1.0`, `toml_writer@1.1.2+spec-1.1.0`, `tungstenite@0.29.0`, `type-safe-id@0.3.2`, `typenum@1.20.1`, `ucd-trie@0.1.7`, `unicase@2.9.0`, `unicode-bidi@0.3.18`, `unicode-normalization@0.1.25`, `unicode-properties@0.1.4`, `unicode-segmentation@1.13.3`, `unicode-width@0.2.2`, `unicode-xid@0.2.6`, `unsynn@0.3.0`, `ureq@2.12.1`, `url@2.5.8`, `utf8_iter@1.0.4`, `utf8parse@0.2.2`, `uuid@1.25.0`, `vcpkg@0.2.15`, `version_check@0.9.5`, `waker-fn@1.2.0`, `wasm-bindgen-futures@0.4.77`, `wasm-bindgen-macro-support@0.2.127`, `wasm-bindgen-macro@0.2.127`, `wasm-bindgen-shared@0.2.127`, `wasm-bindgen@0.2.127`, `wasm-streams@0.4.2`, `wasm-streams@0.5.0`, `web-sys@0.3.104`, `web-time@1.1.0`, `winapi-i686-pc-windows-gnu@0.4.0`, `winapi-x86_64-pc-windows-gnu@0.4.0`, `winapi@0.3.9`, `windows-core@0.62.2`, `windows-implement@0.60.2`, `windows-interface@0.59.3`, `windows-link@0.2.1`, `windows-registry@0.6.1`, `windows-result@0.4.1`, `windows-strings@0.5.1`, `windows-sys@0.48.0`, `windows-sys@0.52.0`, `windows-sys@0.59.0`, `windows-sys@0.60.2`, `windows-sys@0.61.2`, `windows-targets@0.48.5`, `windows-targets@0.52.6`, `windows-targets@0.53.5`, `windows_aarch64_gnullvm@0.48.5`, `windows_aarch64_gnullvm@0.52.6`, `windows_aarch64_gnullvm@0.53.1`, `windows_aarch64_msvc@0.48.5`, `windows_aarch64_msvc@0.52.6`, `windows_aarch64_msvc@0.53.1`, `windows_i686_gnu@0.48.5`, `windows_i686_gnu@0.52.6`, `windows_i686_gnu@0.53.1`, `windows_i686_gnullvm@0.52.6`, `windows_i686_gnullvm@0.53.1`, `windows_i686_msvc@0.48.5`, `windows_i686_msvc@0.52.6`, `windows_i686_msvc@0.53.1`, `windows_x86_64_gnu@0.48.5`, `windows_x86_64_gnu@0.52.6`, `windows_x86_64_gnu@0.53.1`, `windows_x86_64_gnullvm@0.48.5`, `windows_x86_64_gnullvm@0.52.6`, `windows_x86_64_gnullvm@0.53.1`, `windows_x86_64_msvc@0.48.5`, `windows_x86_64_msvc@0.52.6`, `windows_x86_64_msvc@0.53.1`, `xattr@1.6.1`, `yansi@1.0.1`, `zeroize@1.9.0`, `zstd-safe@7.2.4`, `zstd-sys@2.0.16+zstd.1.5.7`

**`MIT`** (136):

`aliasable@0.1.3`, `async-stream-impl@0.3.6`, `async-stream@0.3.6`, `atoi@2.0.0`, `axum-core@0.5.6`, `axum@0.8.9`, `azure_core@0.21.0`, `azure_storage@0.21.0`, `azure_storage_blobs@0.21.0`, `azure_svc_blobstorage@0.21.0`, `bincode@1.3.3`, `bitvec@1.1.1`, `bytecheck@0.6.12`, `bytecheck_derive@0.6.12`, `bytes@1.12.1`, `cfg_aliases@0.2.2`, `combine@4.6.7`, `console@0.15.11`, `const-fnv1a-hash@1.1.0`, `convert_case@0.6.0`, `crunchy@0.2.4`, `darling@0.14.4`, `darling@0.20.11`, `darling@0.21.3`, `darling@0.23.0`, `darling_core@0.14.4`, `darling_core@0.20.11`, `darling_core@0.21.3`, `darling_core@0.23.0`, `darling_macro@0.14.4`, `darling_macro@0.20.11`, `darling_macro@0.21.3`, `darling_macro@0.23.0`, `data-encoding@2.11.1`, `derive_more-impl@2.1.1`, `derive_more@2.1.1`, `dotenvy@0.15.7`, `fastant@0.1.11`, `fs_extra@1.3.0`, `funty@2.0.0`, `generic-array@0.14.7`, `h2@0.4.19`, `handlebars@6.4.4`, `http-body-util@0.1.5`, `http-body@1.1.0`, `hyper-util@0.1.20`, `hyper@1.11.0`, `hyperlocal@0.9.1`, `indicatif@0.17.11`, `infer@0.2.3`, `integer-encoding@3.0.4`, `jsonwebtoken@9.3.1`, `libm@0.2.16`, `libredox@0.1.20`, `libsqlite3-sys@0.30.1`, `lz4-sys@1.11.1+lz4-1.10.0`, `lz4@1.28.1`, `lz4_flex@0.11.6`, `matchers@0.2.0`, `memoffset@0.9.1`, `mime_guess@2.0.5`, `mio@1.2.2`, `multer@3.1.0`, `mutants@0.0.3`, `naive-timer@0.2.0`, `nanoid@0.4.0`, `nix@0.29.0`, `nom@7.1.3`, `nu-ansi-term@0.50.3`, `number_prefix@0.4.0`, `openssl-sys@0.9.117`, `ordered-float@2.10.1`, `ordered-float@4.6.0`, `ordered-float@5.5.0`, `pem@3.0.6`, `pretty@0.12.5`, `ptr_meta@0.1.4`, `ptr_meta_derive@0.1.4`, `quick-xml@0.31.0`, `radium@0.7.0`, `redox_syscall@0.3.5`, `redox_syscall@0.5.18`, `redox_syscall@0.9.3`, `redox_users@0.5.2`, `rend@0.4.2`, `rig-core@0.31.0`, `rkyv@0.7.46`, `rkyv_derive@0.7.46`, `rust_decimal@1.42.1`, `schannel@0.1.29`, `schemars@0.9.0`, `schemars@1.2.2`, `schemars_derive@1.2.2`, `sea-bae@0.2.2`, `seahash@4.1.0`, `sharded-slab@0.1.7`, `simd-adler32@0.3.10`, `slab@0.4.12`, `spin@0.9.9`, `strsim@0.10.0`, `strsim@0.11.1`, `strum@0.26.3`, `strum@0.27.2`, `strum_macros@0.26.4`, `strum_macros@0.27.2`, `synstructure@0.13.2`, `tap@1.0.1`, `testcontainers-modules@0.12.1`, `tokio-macros@2.7.2`, `tokio-native-tls@0.3.1`, `tokio-stream@0.1.19`, `tokio-tungstenite@0.29.0`, `tokio-util@0.7.19`, `tokio@1.53.1`, `toon@0.1.2`, `tower-http@0.6.11`, `tower-layer@0.3.3`, `tower-service@0.3.3`, `tower@0.5.3`, `tracing-attributes@0.1.31`, `tracing-core@0.1.36`, `tracing-futures@0.2.5`, `tracing-log@0.2.0`, `tracing-subscriber@0.3.23`, `tracing@0.1.44`, `try-lock@0.2.5`, `twox-hash@2.1.3`, `typed-arena@2.0.2`, `unsafe-libyaml@0.2.11`, `valuable@0.1.1`, `want@0.3.1`, `winnow@0.7.15`, `winnow@1.0.4`, `wyz@0.5.1`, `zmij@1.0.23`, `zstd@0.13.3`

**`Apache-2.0`** (48):

`arrow-arith@56.2.1`, `arrow-array@56.2.1`, `arrow-buffer@56.2.1`, `arrow-cast@56.2.1`, `arrow-csv@56.2.1`, `arrow-data@56.2.1`, `arrow-ipc@56.2.1`, `arrow-json@56.2.1`, `arrow-ord@56.2.1`, `arrow-row@56.2.1`, `arrow-schema@56.2.1`, `arrow-select@56.2.1`, `arrow-string@56.2.1`, `arrow@56.2.1`, `bamltype-derive@0.1.1`, `bamltype@0.1.1`, `bollard-stubs@1.47.1-rc.27.3.1`, `bollard@0.18.1`, `borsh-derive@1.8.0`, `cmsketch@0.2.4`, `dsir-macros@0.1.1`, `dsir@0.1.1`, `flatbuffers@25.12.19`, `foyer-common@0.20.1`, `foyer-memory@0.20.1`, `foyer-storage@0.20.1`, `foyer@0.20.1`, `hf-hub@0.4.3`, `hyper-named-pipe@0.1.1`, `madsim-macros@0.2.12`, `madsim-tokio@0.2.30`, `madsim@0.2.34`, `memo-map@0.3.3`, `minijinja@2.24.0`, `mixtrics@0.2.5`, `num-modular@0.6.5`, `num-order@1.2.0`, `openssl@0.10.81`, `parquet@56.2.1`, `psy-baml-ids@0.1.1`, `psy-baml-types@0.1.1`, `psy-bstd@0.1.1`, `psy-internal-baml-diagnostics@0.1.1`, `psy-internal-baml-jinja@0.1.1`, `psy-jsonish@0.1.1`, `small_ctor@0.1.2`, `sync_wrapper@1.0.2`, `thrift@0.17.0`

**`Unicode-3.0`** (18):

`icu_collections@2.3.0`, `icu_locale_core@2.3.0`, `icu_normalizer@2.3.0`, `icu_normalizer_data@2.3.0`, `icu_properties@2.3.0`, `icu_properties_data@2.3.0`, `icu_provider@2.3.1`, `litemap@0.8.3`, `potential_utf@0.1.6`, `tinystr@0.8.4`, `writeable@0.6.4`, `yoke-derive@0.8.2`, `yoke@0.8.3`, `zerofrom-derive@0.1.7`, `zerofrom@0.1.8`, `zerotrie@0.2.5`, `zerovec-derive@0.11.6`, `zerovec@0.11.8`

**`MIT OR Unlicense`** (13):

`aho-corasick@1.1.5`, `byteorder@1.5.0`, `csv-core@0.1.13`, `csv@1.4.0`, `jiff-core@0.1.0`, `jiff-static@0.2.35`, `jiff-tzdb-platform@0.1.3`, `jiff-tzdb@0.1.8`, `jiff@0.2.35`, `memchr@2.8.3`, `same-file@1.0.6`, `walkdir@2.5.0`, `winapi-util@0.1.11`

**`BSD-3-Clause`** (7):

`alloc-no-stdlib@2.0.4`, `alloc-stdlib@0.2.4`, `instant@0.1.13`, `redis@0.32.7`, `sha1_smol@1.0.1`, `snap@1.1.2`, `subtle@2.6.1`

**`Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT`** (6):

`linux-raw-sys@0.12.1`, `rustix@1.1.4`, `wasi@0.11.1+wasi-snapshot-preview1`, `wasi@0.9.0+wasi-snapshot-preview1`, `wasip2@1.0.4+wasi-0.2.12`, `wit-bindgen@0.57.1`

**`Apache-2.0 OR ISC OR MIT`** (4):

`hyper-rustls@0.27.9`, `rustls-native-certs@0.8.4`, `rustls-pemfile@2.2.0`, `rustls@0.23.43`

**`Apache-2.0 OR MIT OR Zlib`** (4):

`lru-slab@0.1.2`, `miniz_oxide@0.8.9`, `tinyvec@1.12.0`, `tinyvec_macros@0.1.1`

**`MPL-2.0`** (4):

`ascii_utils@0.9.3`, `colored@2.2.0`, `fast_chemail@0.9.6`, `option-ext@0.2.0`

**`Zlib`** (4):

`foldhash@0.1.5`, `foldhash@0.2.0`, `nanorand@0.7.0`, `zlib-rs@0.6.7`

**`CDLA-Permissive-2.0`** (3):

`webpki-root-certs@1.0.9`, `webpki-roots@0.26.11`, `webpki-roots@1.0.9`

**`ISC`** (3):

`rustls-webpki@0.103.15`, `simple_asn1@0.6.4`, `untrusted@0.9.0`

**`Apache-2.0 OR BSL-1.0 OR MIT`** (2):

`wasite@0.1.0`, `whoami@1.6.1`

**`Apache-2.0 OR BSD-2-Clause OR MIT`** (2):

`zerocopy-derive@0.8.56`, `zerocopy@0.8.56`

**`Apache-2.0 OR LGPL-2.1-or-later OR MIT`** (2):

`r-efi@5.3.0`, `r-efi@6.0.0`

**`(Apache-2.0 OR MIT) AND BSD-3-Clause`** (1):

`encoding_rs@0.8.35`

**`(MIT OR Apache-2.0) AND Unicode-3.0`** (1):

`unicode-ident@1.0.24`

**`0BSD OR Apache-2.0 OR MIT`** (1):

`adler2@2.0.1`

**`Apache-2.0 AND ISC`** (1):

`ring@0.17.14`

**`Apache-2.0 OR BSL-1.0`** (1):

`ryu@1.0.23`

**`BSD-2-Clause`** (1):

`Inflector@0.11.4`

**`BSD-3-Clause AND MIT`** (1):

`brotli@8.0.4`

**`BSD-3-Clause OR MIT`** (1):

`brotli-decompressor@5.0.3`

**`CC0-1.0`** (1):

`tiny-keccak@2.0.2`

**`Apache-2.0 OR CC0-1.0 OR MIT-0`** (1):

`dunce@1.0.5`

**`ISC AND (Apache-2.0 OR ISC)`** (1):

`aws-lc-rs@1.18.0`

**`ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0)`** (1):

`aws-lc-sys@0.44.0`

**`MIT AND BSD-3-Clause`** (1):

`matchit@0.8.4`

</details>

## `apps/desktop/src-tauri/Cargo.lock` — Tauri desktop shell

**429 unique third-party dependencies.** License groups (canonicalized
expressions — `MIT/Apache-2.0`, `MIT OR Apache-2.0`, and `Apache-2.0 OR MIT`
are the same grant written differently):

| License expression | Count |
|---|---|
| `Apache-2.0 OR MIT` | 255 |
| `MIT` | 99 |
| `Apache-2.0 OR MIT OR Zlib` | 20 |
| `Unicode-3.0` | 18 |
| `MIT OR Unlicense` | 11 |
| `MPL-2.0` | 5 |
| `Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT` | 3 |
| `Apache-2.0` | 2 |
| `BSD-3-Clause` | 2 |
| `Apache-2.0 OR BSD-3-Clause OR MIT` | 2 |
| `Apache-2.0 OR LGPL-2.1-or-later OR MIT` | 2 |
| `Zlib` | 2 |
| `(MIT OR Apache-2.0) AND Unicode-3.0` | 1 |
| `0BSD OR Apache-2.0 OR MIT` | 1 |
| `Apache-2.0 AND MIT` | 1 |
| `Apache-2.0 WITH LLVM-exception` | 1 |
| `BSD-3-Clause AND MIT` | 1 |
| `BSD-3-Clause OR MIT` | 1 |
| `Apache-2.0 OR CC0-1.0 OR MIT-0` | 1 |
| `ISC` | 1 |

<details><summary>Full package list by license (429 packages)</summary>

**`Apache-2.0 OR MIT`** (255):

`android_system_properties@0.1.6`, `anyhow@1.0.104`, `atomic-waker@1.1.2`, `autocfg@1.5.1`, `base64@0.21.7`, `base64@0.22.1`, `base64@0.23.1`, `bit-set@0.8.0`, `bit-vec@0.8.0`, `bitflags@1.3.2`, `bitflags@2.13.2`, `block-buffer@0.10.4`, `bs58@0.5.1`, `bumpalo@3.20.3`, `camino@1.2.6`, `cargo-platform@0.1.9`, `cargo_toml@0.22.3`, `cc@1.5.1`, `cesu8@1.1.0`, `cfg-expr@0.15.8`, `cfg-if@1.0.5`, `chrono@0.4.45`, `cookie@0.18.2`, `core-foundation-sys@0.8.7`, `core-foundation@0.10.1`, `core-graphics-types@0.2.0`, `core-graphics@0.25.0`, `cpufeatures@0.2.17`, `crc32fast@1.5.2`, `crossbeam-channel@0.5.17`, `crossbeam-utils@0.8.23`, `crypto-common@0.1.7`, `ctor-proc-macro@0.0.7`, `ctor@0.8.0`, `dbus@0.9.12`, `defmt-macros@1.1.1`, `defmt-parser@1.0.0`, `defmt@1.1.1`, `deranged@0.5.8`, `digest@0.10.7`, `dirs-sys@0.5.0`, `dirs@6.0.0`, `displaydoc@0.2.7`, `dtoa@1.0.11`, `dtor-proc-macro@0.0.6`, `dtor@0.3.0`, `dyn-clone@1.0.20`, `embed_plist@1.2.2`, `equivalent@1.0.2`, `erased-serde@0.4.10`, `fastrand@2.5.0`, `fdeflate@0.3.7`, `field-offset@0.3.6`, `find-msvc-tools@0.1.14`, `flate2@1.1.10`, `fnv@1.0.7`, `foreign-types-macros@0.2.4`, `foreign-types-shared@0.3.1`, `foreign-types@0.5.0`, `form_urlencoded@1.2.2`, `futures-channel@0.3.34`, `futures-core@0.3.34`, `futures-executor@0.3.34`, `futures-io@0.3.34`, `futures-macro@0.3.34`, `futures-sink@0.3.34`, `futures-task@0.3.34`, `futures-util@0.3.34`, `getrandom@0.3.4`, `getrandom@0.4.3`, `glob@0.3.4`, `hashbrown@0.12.3`, `hashbrown@0.17.1`, `heck@0.4.1`, `heck@0.5.0`, `hex@0.4.3`, `html5ever@0.38.0`, `http@1.5.0`, `httparse@1.10.1`, `iana-time-zone-haiku@0.1.2`, `iana-time-zone@0.1.65`, `ident_case@1.0.1`, `idna@1.1.0`, `idna_adapter@1.2.2`, `indexmap@1.9.3`, `indexmap@2.14.2`, `ipnet@2.12.2`, `itoa@1.0.18`, `jni-sys-macros@0.4.1`, `jni-sys@0.3.1`, `jni-sys@0.4.1`, `jni@0.21.1`, `js-sys@0.3.106`, `json-patch@3.0.1`, `jsonptr@0.6.3`, `keyboard-types@0.7.0`, `libappindicator-sys@0.9.0`, `libappindicator@0.9.0`, `libc@0.2.189`, `libdbus-sys@0.2.7`, `lock_api@0.4.14`, `log@0.4.34`, `markup5ever@0.38.0`, `mime@0.3.17`, `muda@0.19.3`, `ndk-sys@0.6.0+11769913`, `ndk@0.9.0`, `num-conv@0.2.2`, `num-traits@0.2.19`, `once_cell@1.21.4`, `parking_lot@0.12.5`, `parking_lot_core@0.9.12`, `percent-encoding@2.3.2`, `pin-project-lite@0.2.17`, `pkg-config@0.3.34`, `png@0.17.16`, `png@0.18.1`, `portable-atomic-util@0.2.8`, `portable-atomic@1.15.0`, `powerfmt@0.2.0`, `proc-macro-crate@1.3.1`, `proc-macro-crate@2.0.2`, `proc-macro-crate@3.5.0`, `proc-macro-error-attr@1.0.4`, `proc-macro-error@1.0.4`, `proc-macro2@1.0.107`, `quote@1.0.47`, `ref-cast-impl@1.0.27`, `ref-cast@1.0.27`, `regex-automata@0.4.18`, `regex-syntax@0.8.11`, `regex@1.13.1`, `reqwest@0.13.5`, `rustc-hash@2.1.3`, `rustc_version@0.4.1`, `rustversion@1.0.23`, `scopeguard@1.2.0`, `semver@1.0.28`, `serde-untagged@0.1.9`, `serde@1.0.229`, `serde_core@1.0.229`, `serde_derive@1.0.229`, `serde_derive_internals@0.29.1`, `serde_json@1.0.151`, `serde_repr@0.1.21`, `serde_spanned@0.6.9`, `serde_spanned@1.1.1`, `serde_with@3.23.0`, `serde_with_macros@3.23.0`, `serialize-to-javascript-impl@0.1.2`, `serialize-to-javascript@0.1.2`, `servo_arc@0.4.3`, `sha2@0.10.9`, `shlex@2.0.1`, `siphasher@1.0.4`, `smallvec@1.16.2`, `socket2@0.6.5`, `softbuffer@0.4.8`, `stable_deref_trait@1.2.1`, `string_cache@0.9.0`, `string_cache_codegen@0.6.1`, `swift-rs@1.0.8`, `syn@1.0.109`, `syn@2.0.119`, `syn@3.0.6`, `system-deps@6.2.2`, `tao-macros@0.1.4`, `tauri-build@2.6.3`, `tauri-codegen@2.6.3`, `tauri-macros@2.6.3`, `tauri-runtime-wry@2.11.4`, `tauri-runtime@2.11.3`, `tauri-utils@2.9.3`, `tauri@2.11.6`, `tendril@0.5.1`, `thiserror-impl@1.0.69`, `thiserror-impl@2.0.21`, `thiserror@1.0.69`, `thiserror@2.0.21`, `time-core@0.1.9`, `time-macros@0.2.32`, `time@0.3.55`, `toml@0.8.2`, `toml@0.9.12+spec-1.1.0`, `toml@1.1.6+spec-1.1.0`, `toml_datetime@0.6.3`, `toml_datetime@0.7.5+spec-1.1.0`, `toml_datetime@1.1.1+spec-1.1.0`, `toml_edit@0.19.15`, `toml_edit@0.20.2`, `toml_edit@0.25.15+spec-1.1.0`, `toml_parser@1.1.3+spec-1.1.0`, `toml_writer@1.1.2+spec-1.1.0`, `tray-icon@0.24.2`, `typeid@1.0.3`, `typenum@1.20.1`, `unic-char-property@0.9.0`, `unic-char-range@0.9.0`, `unic-common@0.9.0`, `unic-ucd-ident@0.9.0`, `unic-ucd-version@0.9.0`, `unicode-segmentation@1.13.3`, `url@2.5.8`, `utf8_iter@1.0.4`, `uuid@1.26.1`, `version_check@0.9.5`, `wasm-bindgen-futures@0.4.79`, `wasm-bindgen-macro-support@0.2.129`, `wasm-bindgen-macro@0.2.129`, `wasm-bindgen-shared@0.2.129`, `wasm-bindgen@0.2.129`, `wasm-streams@0.5.0`, `web-sys@0.3.106`, `web_atoms@0.2.6`, `winapi-i686-pc-windows-gnu@0.4.0`, `winapi-x86_64-pc-windows-gnu@0.4.0`, `winapi@0.3.9`, `window-vibrancy@0.6.0`, `windows-collections@0.2.0`, `windows-core@0.61.2`, `windows-core@0.62.2`, `windows-future@0.2.1`, `windows-implement@0.60.2`, `windows-interface@0.59.3`, `windows-link@0.1.3`, `windows-link@0.2.1`, `windows-numerics@0.2.0`, `windows-result@0.3.4`, `windows-result@0.4.1`, `windows-strings@0.4.2`, `windows-strings@0.5.1`, `windows-sys@0.45.0`, `windows-sys@0.59.0`, `windows-sys@0.61.2`, `windows-targets@0.42.2`, `windows-targets@0.52.6`, `windows-threading@0.1.0`, `windows-version@0.1.7`, `windows@0.61.3`, `windows_aarch64_gnullvm@0.42.2`, `windows_aarch64_gnullvm@0.52.6`, `windows_aarch64_msvc@0.42.2`, `windows_aarch64_msvc@0.52.6`, `windows_i686_gnu@0.42.2`, `windows_i686_gnu@0.52.6`, `windows_i686_gnullvm@0.52.6`, `windows_i686_msvc@0.42.2`, `windows_i686_msvc@0.52.6`, `windows_x86_64_gnu@0.42.2`, `windows_x86_64_gnu@0.52.6`, `windows_x86_64_gnullvm@0.42.2`, `windows_x86_64_gnullvm@0.52.6`, `windows_x86_64_msvc@0.42.2`, `windows_x86_64_msvc@0.52.6`, `wry@0.55.1`

**`MIT`** (99):

`atk-sys@0.18.2`, `atk@0.18.2`, `block2@0.6.2`, `bytes@1.12.1`, `cairo-rs@0.18.5`, `cairo-sys-rs@0.18.2`, `cargo_metadata@0.19.2`, `cfb@0.7.3`, `combine@4.6.8`, `darling@0.24.1`, `darling_core@0.24.1`, `darling_macro@0.24.1`, `derive_more-impl@2.1.1`, `derive_more@2.1.1`, `dlopen2@0.8.2`, `dlopen2_derive@0.4.3`, `dom_query@0.27.0`, `embed-resource@3.0.11`, `gdk-pixbuf-sys@0.18.0`, `gdk-pixbuf@0.18.5`, `gdk-sys@0.18.2`, `gdk@0.18.2`, `gdkwayland-sys@0.18.2`, `gdkx11-sys@0.18.2`, `gdkx11@0.18.2`, `generic-array@0.14.7`, `gio-sys@0.18.1`, `gio@0.18.4`, `glib-macros@0.18.5`, `glib-sys@0.18.1`, `glib@0.18.5`, `gobject-sys@0.18.0`, `gtk-sys@0.18.2`, `gtk3-macros@0.18.2`, `gtk@0.18.2`, `http-body-util@0.1.5`, `http-body@1.1.0`, `hyper-util@0.1.21`, `hyper@1.11.1`, `ico@0.5.0`, `infer@0.19.0`, `javascriptcore-rs-sys@1.1.1`, `javascriptcore-rs@1.1.2`, `libredox@0.1.25`, `memoffset@0.9.1`, `mio@1.2.3`, `new_debug_unreachable@1.0.6`, `objc2-encode@4.1.0`, `objc2-foundation@0.3.2`, `objc2@0.6.4`, `pango-sys@0.18.0`, `pango@0.18.3`, `phf@0.13.1`, `phf_codegen@0.13.1`, `phf_generator@0.13.1`, `phf_macros@0.13.1`, `phf_shared@0.13.1`, `plist@1.10.1`, `precomputed-hash@0.1.1`, `quick-xml@0.42.0`, `redox_syscall@0.5.18`, `redox_users@0.5.3`, `schemars@0.8.22`, `schemars@0.9.0`, `schemars@1.2.2`, `schemars_derive@0.8.22`, `simd-adler32@0.3.10`, `slab@0.4.12`, `soup3-sys@0.5.0`, `soup3@0.5.0`, `strsim@0.11.1`, `synstructure@0.14.0`, `tauri-winres@0.3.6`, `tokio-util@0.7.19`, `tokio@1.53.1`, `tower-http@0.6.11`, `tower-layer@0.3.3`, `tower-service@0.3.3`, `tower@0.5.3`, `tracing-core@0.1.36`, `tracing@0.1.44`, `try-lock@0.2.5`, `urlpattern@0.3.0`, `version-compare@0.2.1`, `vswhom-sys@0.1.3`, `vswhom@0.1.0`, `want@0.3.1`, `webkit2gtk-sys@2.0.2`, `webkit2gtk@2.0.2`, `webview2-com-macros@0.8.1`, `webview2-com-sys@0.38.2`, `webview2-com@0.38.2`, `winnow@0.5.40`, `winnow@0.7.15`, `winnow@1.0.4`, `winreg@0.55.0`, `x11-dl@2.21.0`, `x11@2.21.0`, `zmij@1.0.23`

**`Apache-2.0 OR MIT OR Zlib`** (20):

`bytemuck@1.25.2`, `dispatch2@0.3.1`, `miniz_oxide@0.8.9`, `miniz_oxide@0.9.1`, `objc2-app-kit@0.3.2`, `objc2-cloud-kit@0.3.2`, `objc2-core-data@0.3.2`, `objc2-core-foundation@0.3.2`, `objc2-core-graphics@0.3.2`, `objc2-core-image@0.3.2`, `objc2-core-location@0.3.2`, `objc2-core-text@0.3.2`, `objc2-exception-helper@0.1.1`, `objc2-io-surface@0.3.2`, `objc2-quartz-core@0.3.2`, `objc2-ui-kit@0.3.2`, `objc2-user-notifications@0.3.2`, `objc2-web-kit@0.3.2`, `raw-window-handle@0.6.2`, `tinyvec@1.13.3`

**`Unicode-3.0`** (18):

`icu_collections@2.3.0`, `icu_locale_core@2.3.0`, `icu_normalizer@2.3.0`, `icu_normalizer_data@2.3.0`, `icu_properties@2.3.0`, `icu_properties_data@2.3.0`, `icu_provider@2.3.1`, `litemap@0.8.3`, `potential_utf@0.1.6`, `tinystr@0.8.4`, `writeable@0.6.4`, `yoke-derive@0.8.3`, `yoke@0.8.3`, `zerofrom-derive@0.1.8`, `zerofrom@0.1.8`, `zerotrie@0.2.5`, `zerovec-derive@0.11.6`, `zerovec@0.11.8`

**`MIT OR Unlicense`** (11):

`aho-corasick@1.1.5`, `byteorder@1.5.0`, `jiff-core@0.1.1`, `jiff-static@0.2.37`, `jiff-tzdb-platform@0.1.3`, `jiff-tzdb@0.1.8`, `jiff@0.2.37`, `memchr@2.8.3`, `same-file@1.0.6`, `walkdir@2.5.0`, `winapi-util@0.1.11`

**`MPL-2.0`** (5):

`cssparser-macros@0.6.1`, `cssparser@0.36.0`, `dtoa-short@0.3.5`, `option-ext@0.2.0`, `selectors@0.36.1`

**`Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT`** (3):

`wasi@0.11.1+wasi-snapshot-preview1`, `wasip2@1.0.4+wasi-0.2.12`, `wit-bindgen@0.57.1`

**`Apache-2.0`** (2):

`sync_wrapper@1.0.2`, `tao@0.35.3`

**`BSD-3-Clause`** (2):

`alloc-no-stdlib@2.0.4`, `alloc-stdlib@0.2.4`

**`Apache-2.0 OR BSD-3-Clause OR MIT`** (2):

`num_enum@0.7.6`, `num_enum_derive@0.7.6`

**`Apache-2.0 OR LGPL-2.1-or-later OR MIT`** (2):

`r-efi@5.3.0`, `r-efi@6.0.0`

**`Zlib`** (2):

`foldhash@0.2.0`, `zlib-rs@0.6.8`

**`(MIT OR Apache-2.0) AND Unicode-3.0`** (1):

`unicode-ident@1.0.26`

**`0BSD OR Apache-2.0 OR MIT`** (1):

`adler2@2.0.1`

**`Apache-2.0 AND MIT`** (1):

`dpi@0.1.2`

**`Apache-2.0 WITH LLVM-exception`** (1):

`target-lexicon@0.12.16`

**`BSD-3-Clause AND MIT`** (1):

`brotli@8.0.4`

**`BSD-3-Clause OR MIT`** (1):

`brotli-decompressor@5.0.3`

**`Apache-2.0 OR CC0-1.0 OR MIT-0`** (1):

`dunce@1.0.5`

**`ISC`** (1):

`libloading@0.7.4`

</details>

## `package-lock.json` — npm workspaces (all workspace packages)

**1227 unique third-party dependencies.** License groups (canonicalized
expressions — `MIT/Apache-2.0`, `MIT OR Apache-2.0`, and `Apache-2.0 OR MIT`
are the same grant written differently):

| License expression | Count |
|---|---|
| `MIT` | 1051 |
| `ISC` | 51 |
| `BSD-3-Clause` | 28 |
| `Apache-2.0` | 27 |
| `BSD-2-Clause` | 23 |
| `Apache-2.0 OR MIT` | 12 |
| `MPL-2.0` | 12 |
| `BlueOak-1.0.0` | 9 |
| `(CC0-1.0 OR MIT)` | 3 |
| `0BSD` | 2 |
| `Unlicense` | 2 |
| `(BSD-3-Clause OR GPL-2.0)` | 1 |
| `(Apache-2.0 OR MIT)` | 1 |
| `CC-BY-4.0` | 1 |
| `CC0-1.0` | 1 |
| `MIT AND Apache-2.0` | 1 |
| `MIT-0` | 1 |
| `Python-2.0` | 1 |

<details><summary>Full package list by license (1227 packages)</summary>

**`MIT`** (1051):

`@0no-co/graphql.web@1.3.2`, `@adobe/css-tools@4.5.0`, `@alloc/quick-lru@5.2.0`, `@asamuzakjp/css-color@3.2.0`, `@babel/code-frame@7.29.7`, `@babel/compat-data@7.29.7`, `@babel/core@7.29.7`, `@babel/generator@7.29.7`, `@babel/helper-annotate-as-pure@7.29.7`, `@babel/helper-compilation-targets@7.29.7`, `@babel/helper-create-class-features-plugin@7.29.7`, `@babel/helper-create-regexp-features-plugin@7.29.7`, `@babel/helper-define-polyfill-provider@0.6.8`, `@babel/helper-globals@7.29.7`, `@babel/helper-member-expression-to-functions@7.29.7`, `@babel/helper-module-imports@7.29.7`, `@babel/helper-module-transforms@7.29.7`, `@babel/helper-optimise-call-expression@7.29.7`, `@babel/helper-plugin-utils@7.29.7`, `@babel/helper-remap-async-to-generator@7.29.7`, `@babel/helper-replace-supers@7.29.7`, `@babel/helper-skip-transparent-expression-wrappers@7.29.7`, `@babel/helper-string-parser@7.29.7`, `@babel/helper-validator-identifier@7.29.7`, `@babel/helper-validator-option@7.29.7`, `@babel/helper-wrap-function@7.29.7`, `@babel/helpers@7.29.7`, `@babel/parser@7.29.7`, `@babel/plugin-proposal-decorators@7.29.7`, `@babel/plugin-proposal-export-default-from@7.29.7`, `@babel/plugin-syntax-async-generators@7.8.4`, `@babel/plugin-syntax-bigint@7.8.3`, `@babel/plugin-syntax-class-properties@7.12.13`, `@babel/plugin-syntax-class-static-block@7.14.5`, `@babel/plugin-syntax-decorators@7.29.7`, `@babel/plugin-syntax-dynamic-import@7.8.3`, `@babel/plugin-syntax-export-default-from@7.29.7`, `@babel/plugin-syntax-flow@7.29.7`, `@babel/plugin-syntax-import-attributes@7.29.7`, `@babel/plugin-syntax-import-meta@7.10.4`, `@babel/plugin-syntax-json-strings@7.8.3`, `@babel/plugin-syntax-jsx@7.29.7`, `@babel/plugin-syntax-logical-assignment-operators@7.10.4`, `@babel/plugin-syntax-nullish-coalescing-operator@7.8.3`, `@babel/plugin-syntax-numeric-separator@7.10.4`, `@babel/plugin-syntax-object-rest-spread@7.8.3`, `@babel/plugin-syntax-optional-catch-binding@7.8.3`, `@babel/plugin-syntax-optional-chaining@7.8.3`, `@babel/plugin-syntax-private-property-in-object@7.14.5`, `@babel/plugin-syntax-top-level-await@7.14.5`, `@babel/plugin-syntax-typescript@7.29.7`, `@babel/plugin-transform-arrow-functions@7.29.7`, `@babel/plugin-transform-async-generator-functions@7.29.7`, `@babel/plugin-transform-async-to-generator@7.29.7`, `@babel/plugin-transform-block-scoping@7.29.7`, `@babel/plugin-transform-class-properties@7.29.7`, `@babel/plugin-transform-class-static-block@7.29.7`, `@babel/plugin-transform-classes@7.29.7`, `@babel/plugin-transform-destructuring@7.29.7`, `@babel/plugin-transform-export-namespace-from@7.29.7`, `@babel/plugin-transform-flow-strip-types@7.29.7`, `@babel/plugin-transform-for-of@7.29.7`, `@babel/plugin-transform-logical-assignment-operators@7.29.7`, `@babel/plugin-transform-modules-commonjs@7.29.7`, `@babel/plugin-transform-named-capturing-groups-regex@7.29.7`, `@babel/plugin-transform-nullish-coalescing-operator@7.29.7`, `@babel/plugin-transform-object-rest-spread@7.29.7`, `@babel/plugin-transform-optional-catch-binding@7.29.7`, `@babel/plugin-transform-optional-chaining@7.29.7`, `@babel/plugin-transform-parameters@7.29.7`, `@babel/plugin-transform-private-methods@7.29.7`, `@babel/plugin-transform-private-property-in-object@7.29.7`, `@babel/plugin-transform-react-display-name@7.29.7`, `@babel/plugin-transform-react-jsx-development@7.29.7`, `@babel/plugin-transform-react-jsx-self@7.29.7`, `@babel/plugin-transform-react-jsx-source@7.29.7`, `@babel/plugin-transform-react-jsx@7.29.7`, `@babel/plugin-transform-react-pure-annotations@7.29.7`, `@babel/plugin-transform-regenerator@7.29.8`, `@babel/plugin-transform-runtime@7.29.7`, `@babel/plugin-transform-shorthand-properties@7.29.7`, `@babel/plugin-transform-template-literals@7.29.7`, `@babel/plugin-transform-typescript@7.29.9`, `@babel/plugin-transform-unicode-regex@7.29.7`, `@babel/preset-typescript@7.29.7`, `@babel/runtime@7.29.7`, `@babel/template@7.29.7`, `@babel/traverse@7.29.7`, `@babel/types@7.29.7`, `@bcoe/v8-coverage@0.2.3`, `@csstools/css-calc@2.1.4`, `@csstools/css-color-parser@3.1.0`, `@csstools/css-parser-algorithms@3.0.5`, `@csstools/css-tokenizer@3.0.4`, `@egjs/hammerjs@2.0.17`, `@emnapi/core@1.10.0`, `@emnapi/runtime@1.10.0`, `@emnapi/wasi-threads@1.2.1`, `@esbuild/aix-ppc64@0.21.5`, `@esbuild/android-arm64@0.21.5`, `@esbuild/android-arm@0.21.5`, `@esbuild/android-x64@0.21.5`, `@esbuild/darwin-arm64@0.21.5`, `@esbuild/darwin-x64@0.21.5`, `@esbuild/freebsd-arm64@0.21.5`, `@esbuild/freebsd-x64@0.21.5`, `@esbuild/linux-arm64@0.21.5`, `@esbuild/linux-arm@0.21.5`, `@esbuild/linux-ia32@0.21.5`, `@esbuild/linux-loong64@0.21.5`, `@esbuild/linux-mips64el@0.21.5`, `@esbuild/linux-ppc64@0.21.5`, `@esbuild/linux-riscv64@0.21.5`, `@esbuild/linux-s390x@0.21.5`, `@esbuild/linux-x64@0.21.5`, `@esbuild/netbsd-x64@0.21.5`, `@esbuild/openbsd-x64@0.21.5`, `@esbuild/sunos-x64@0.21.5`, `@esbuild/win32-arm64@0.21.5`, `@esbuild/win32-ia32@0.21.5`, `@esbuild/win32-x64@0.21.5`, `@eslint-community/eslint-utils@4.9.1`, `@eslint-community/regexpp@4.12.2`, `@eslint/eslintrc@2.1.4`, `@eslint/js@8.57.1`, `@expo/cli@57.0.27`, `@expo/code-signing-certificates@0.0.6`, `@expo/config-plugins@57.0.9`, `@expo/config-types@57.0.2`, `@expo/config@57.0.9`, `@expo/devcert@1.2.1`, `@expo/devtools@57.0.1`, `@expo/dom-webview@57.0.1`, `@expo/env@2.4.3`, `@expo/expo-modules-macros-plugin@0.6.1`, `@expo/fingerprint@0.20.13`, `@expo/image-utils@0.11.5`, `@expo/inline-modules@0.1.7`, `@expo/json-file@11.0.1`, `@expo/local-build-cache-provider@57.0.8`, `@expo/log-box@57.0.4`, `@expo/metro-config@57.0.12`, `@expo/metro-file-map@57.0.3`, `@expo/metro-runtime@57.0.16`, `@expo/metro@56.0.2`, `@expo/osascript@2.7.1`, `@expo/package-manager@1.13.1`, `@expo/plist@0.8.1`, `@expo/prebuild-config@57.0.16`, `@expo/require-utils@57.0.5`, `@expo/router-server@57.0.11`, `@expo/schema-utils@57.0.2`, `@expo/sdk-runtime-versions@1.0.0`, `@expo/spawn-async@1.8.0`, `@expo/sudo-prompt@9.3.2`, `@expo/ui@57.0.21`, `@expo/ws-tunnel@2.0.0`, `@istanbuljs/schema@0.1.6`, `@jest/console@29.7.0`, `@jest/console@30.5.2`, `@jest/core@29.7.0`, `@jest/core@30.5.2`, `@jest/create-cache-key-function@29.7.0`, `@jest/diff-sequences@30.5.0`, `@jest/environment@29.7.0`, `@jest/environment@30.5.2`, `@jest/expect-utils@29.7.0`, `@jest/expect-utils@30.5.2`, `@jest/expect@29.7.0`, `@jest/expect@30.5.2`, `@jest/fake-timers@29.7.0`, `@jest/fake-timers@30.5.2`, `@jest/get-type@30.5.0`, `@jest/globals@29.7.0`, `@jest/globals@30.5.2`, `@jest/pattern@30.5.0`, `@jest/react-is-18@18.3.1`, `@jest/react-is-19@19.3.0`, `@jest/reporters@29.7.0`, `@jest/reporters@30.5.2`, `@jest/schemas@29.6.3`, `@jest/schemas@30.5.0`, `@jest/snapshot-utils@30.5.1`, `@jest/source-map@29.6.3`, `@jest/source-map@30.5.2`, `@jest/test-result@29.7.0`, `@jest/test-result@30.5.2`, `@jest/test-sequencer@29.7.0`, `@jest/test-sequencer@30.5.2`, `@jest/transform@29.7.0`, `@jest/transform@30.5.2`, `@jest/types@29.6.3`, `@jest/types@30.5.1`, `@jridgewell/gen-mapping@0.3.13`, `@jridgewell/remapping@2.3.5`, `@jridgewell/resolve-uri@3.1.2`, `@jridgewell/source-map@0.3.11`, `@jridgewell/sourcemap-codec@1.5.5`, `@jridgewell/trace-mapping@0.3.31`, `@napi-rs/wasm-runtime@1.2.4`, `@next/env@14.2.35`, `@next/swc-darwin-arm64@14.2.33`, `@next/swc-darwin-x64@14.2.33`, `@next/swc-linux-arm64-gnu@14.2.33`, `@next/swc-linux-arm64-musl@14.2.33`, `@next/swc-linux-x64-gnu@14.2.33`, `@next/swc-linux-x64-musl@14.2.33`, `@next/swc-win32-arm64-msvc@14.2.33`, `@next/swc-win32-ia32-msvc@14.2.33`, `@next/swc-win32-x64-msvc@14.2.33`, `@nodelib/fs.scandir@2.1.5`, `@nodelib/fs.stat@2.0.5`, `@nodelib/fs.walk@1.2.8`, `@parcel/watcher-android-arm64@2.6.0`, `@parcel/watcher-darwin-arm64@2.6.0`, `@parcel/watcher-darwin-x64@2.6.0`, `@parcel/watcher-freebsd-x64@2.6.0`, `@parcel/watcher-linux-arm-glibc@2.6.0`, `@parcel/watcher-linux-arm-musl@2.6.0`, `@parcel/watcher-linux-arm64-glibc@2.6.0`, `@parcel/watcher-linux-arm64-musl@2.6.0`, `@parcel/watcher-linux-x64-glibc@2.6.0`, `@parcel/watcher-linux-x64-musl@2.6.0`, `@parcel/watcher-win32-arm64@2.6.0`, `@parcel/watcher-win32-x64@2.6.0`, `@parcel/watcher@2.6.0`, `@pkgjs/parseargs@0.11.0`, `@pkgr/core@0.3.6`, `@radix-ui/primitive@1.1.7`, `@radix-ui/react-collection@1.1.15`, `@radix-ui/react-compose-refs@1.1.5`, `@radix-ui/react-context@1.2.2`, `@radix-ui/react-dialog@1.1.23`, `@radix-ui/react-direction@1.1.4`, `@radix-ui/react-dismissable-layer@1.1.19`, `@radix-ui/react-focus-guards@1.1.6`, `@radix-ui/react-focus-scope@1.1.16`, `@radix-ui/react-id@1.1.4`, `@radix-ui/react-portal@1.1.17`, `@radix-ui/react-presence@1.1.10`, `@radix-ui/react-primitive@2.1.10`, `@radix-ui/react-roving-focus@1.1.19`, `@radix-ui/react-slot@1.3.3`, `@radix-ui/react-tabs@1.1.21`, `@radix-ui/react-use-callback-ref@1.1.4`, `@radix-ui/react-use-controllable-state@1.2.6`, `@radix-ui/react-use-effect-event@0.0.5`, `@radix-ui/react-use-is-hydrated@0.1.3`, `@radix-ui/react-use-layout-effect@1.1.4`, `@react-native-async-storage/async-storage@3.1.1`, `@react-native-masked-view/masked-view@0.3.2`, `@react-native/assets-registry@0.86.3`, `@react-native/babel-plugin-codegen@0.86.3`, `@react-native/babel-preset@0.86.3`, `@react-native/codegen@0.86.3`, `@react-native/community-cli-plugin@0.86.3`, `@react-native/debugger-shell@0.86.3`, `@react-native/dev-middleware@0.86.3`, `@react-native/gradle-plugin@0.86.3`, `@react-native/jest-preset@0.86.3`, `@react-native/js-polyfills@0.86.3`, `@react-native/metro-babel-transformer@0.86.3`, `@react-native/metro-config@0.86.3`, `@react-native/normalize-colors@0.74.89`, `@react-native/normalize-colors@0.86.3`, `@react-native/virtualized-lists@0.86.3`, `@rollup/rollup-android-arm-eabi@4.62.2`, `@rollup/rollup-android-arm64@4.62.2`, `@rollup/rollup-darwin-arm64@4.62.2`, `@rollup/rollup-darwin-x64@4.62.2`, `@rollup/rollup-freebsd-arm64@4.62.2`, `@rollup/rollup-freebsd-x64@4.62.2`, `@rollup/rollup-linux-arm-gnueabihf@4.62.2`, `@rollup/rollup-linux-arm-musleabihf@4.62.2`, `@rollup/rollup-linux-arm64-gnu@4.62.2`, `@rollup/rollup-linux-arm64-musl@4.62.2`, `@rollup/rollup-linux-loong64-gnu@4.62.2`, `@rollup/rollup-linux-loong64-musl@4.62.2`, `@rollup/rollup-linux-ppc64-gnu@4.62.2`, `@rollup/rollup-linux-ppc64-musl@4.62.2`, `@rollup/rollup-linux-riscv64-gnu@4.62.2`, `@rollup/rollup-linux-riscv64-musl@4.62.2`, `@rollup/rollup-linux-s390x-gnu@4.62.2`, `@rollup/rollup-linux-x64-gnu@4.62.2`, `@rollup/rollup-linux-x64-musl@4.62.2`, `@rollup/rollup-openbsd-x64@4.62.2`, `@rollup/rollup-openharmony-arm64@4.62.2`, `@rollup/rollup-win32-arm64-msvc@4.62.2`, `@rollup/rollup-win32-ia32-msvc@4.62.2`, `@rollup/rollup-win32-x64-gnu@4.62.2`, `@rollup/rollup-win32-x64-msvc@4.62.2`, `@sinclair/typebox@0.27.12`, `@sinclair/typebox@0.34.52`, `@tanstack/query-core@5.102.8`, `@tanstack/react-query@5.102.8`, `@tanstack/react-table@8.20.5`, `@tanstack/table-core@8.20.5`, `@testing-library/dom@10.4.0`, `@testing-library/jest-dom@6.5.0`, `@testing-library/jest-dom@6.6.3`, `@testing-library/react-native@13.3.3`, `@testing-library/react@16.0.1`, `@tootallnate/once@2.0.1`, `@turbo/darwin-64@2.10.0`, `@turbo/darwin-arm64@2.10.0`, `@turbo/linux-64@2.10.0`, `@turbo/linux-arm64@2.10.0`, `@turbo/windows-64@2.10.0`, `@turbo/windows-arm64@2.10.0`, `@tybys/wasm-util@0.10.4`, `@types/aria-query@5.0.4`, `@types/babel__core@7.20.5`, `@types/babel__generator@7.27.0`, `@types/babel__template@7.4.4`, `@types/babel__traverse@7.28.0`, `@types/estree@1.0.9`, `@types/graceful-fs@4.1.9`, `@types/hammerjs@2.0.46`, `@types/istanbul-lib-coverage@2.0.6`, `@types/istanbul-lib-report@3.0.3`, `@types/istanbul-reports@3.0.4`, `@types/jest@30.0.0`, `@types/jsdom@20.0.1`, `@types/node@20.16.11`, `@types/prop-types@15.7.15`, `@types/react-dom@18.3.1`, `@types/react-test-renderer@19.3.0`, `@types/react@18.3.12`, `@types/react@19.2.18`, `@types/stack-utils@2.0.3`, `@types/tough-cookie@4.0.5`, `@types/yargs-parser@21.0.3`, `@types/yargs@17.0.35`, `@typescript-eslint/eslint-plugin@7.18.0`, `@typescript-eslint/scope-manager@7.18.0`, `@typescript-eslint/type-utils@7.18.0`, `@typescript-eslint/types@7.18.0`, `@typescript-eslint/utils@7.18.0`, `@typescript-eslint/visitor-keys@7.18.0`, `@unrs/resolver-binding-android-arm-eabi@1.12.2`, `@unrs/resolver-binding-android-arm64@1.12.2`, `@unrs/resolver-binding-darwin-arm64@1.12.2`, `@unrs/resolver-binding-darwin-x64@1.12.2`, `@unrs/resolver-binding-freebsd-x64@1.12.2`, `@unrs/resolver-binding-linux-arm-gnueabihf@1.12.2`, `@unrs/resolver-binding-linux-arm-musleabihf@1.12.2`, `@unrs/resolver-binding-linux-arm64-gnu@1.12.2`, `@unrs/resolver-binding-linux-arm64-musl@1.12.2`, `@unrs/resolver-binding-linux-loong64-gnu@1.12.2`, `@unrs/resolver-binding-linux-loong64-musl@1.12.2`, `@unrs/resolver-binding-linux-ppc64-gnu@1.12.2`, `@unrs/resolver-binding-linux-riscv64-gnu@1.12.2`, `@unrs/resolver-binding-linux-riscv64-musl@1.12.2`, `@unrs/resolver-binding-linux-s390x-gnu@1.12.2`, `@unrs/resolver-binding-linux-x64-gnu@1.12.2`, `@unrs/resolver-binding-linux-x64-musl@1.12.2`, `@unrs/resolver-binding-openharmony-arm64@1.12.2`, `@unrs/resolver-binding-wasm32-wasi@1.12.2`, `@unrs/resolver-binding-win32-arm64-msvc@1.12.2`, `@unrs/resolver-binding-win32-ia32-msvc@1.12.2`, `@unrs/resolver-binding-win32-x64-msvc@1.12.2`, `@urql/core@6.0.3`, `@vitejs/plugin-react@4.3.2`, `@vitejs/plugin-react@4.3.3`, `@vitest/expect@2.1.3`, `@vitest/expect@2.1.5`, `@vitest/mocker@2.1.3`, `@vitest/mocker@2.1.5`, `@vitest/pretty-format@2.1.3`, `@vitest/pretty-format@2.1.5`, `@vitest/pretty-format@2.1.9`, `@vitest/runner@2.1.3`, `@vitest/runner@2.1.5`, `@vitest/snapshot@2.1.3`, `@vitest/snapshot@2.1.5`, `@vitest/spy@2.1.3`, `@vitest/spy@2.1.5`, `@vitest/utils@2.1.3`, `@vitest/utils@2.1.5`, `@xmldom/xmldom@0.8.15`, `@xmldom/xmldom@0.9.12`, `abort-controller@3.0.0`, `accepts@1.3.8`, `accepts@2.0.0`, `acorn-globals@7.0.1`, `acorn-jsx@5.3.2`, `acorn-walk@8.3.5`, `acorn@8.17.0`, `agent-base@6.0.2`, `agent-base@7.1.4`, `agent-cli-detector@0.1.7`, `ajv@6.15.0`, `anser@1.4.10`, `ansi-escapes@4.3.2`, `ansi-escapes@6.2.1`, `ansi-regex@4.1.1`, `ansi-regex@5.0.1`, `ansi-regex@6.4.0`, `ansi-styles@3.2.1`, `ansi-styles@4.3.0`, `ansi-styles@5.2.0`, `ansi-styles@6.2.3`, `any-promise@1.3.0`, `arg@5.0.2`, `argparse@1.0.10`, `aria-hidden@1.2.6`, `array-union@2.1.0`, `asap@2.0.6`, `assertion-error@2.0.1`, `asynckit@0.4.0`, `autoprefixer@10.4.20`, `babel-jest@29.7.0`, `babel-jest@30.5.2`, `babel-plugin-jest-hoist@29.6.3`, `babel-plugin-jest-hoist@30.5.0`, `babel-plugin-polyfill-corejs2@0.4.17`, `babel-plugin-polyfill-corejs3@0.13.0`, `babel-plugin-polyfill-regenerator@0.6.8`, `babel-plugin-react-compiler@1.0.0`, `babel-plugin-react-native-web@0.21.3`, `babel-plugin-syntax-hermes-parser@0.36.0`, `babel-plugin-transform-flow-enums@0.0.2`, `babel-preset-current-node-syntax@1.2.0`, `babel-preset-expo@57.0.13`, `babel-preset-jest@29.6.3`, `babel-preset-jest@30.5.0`, `balanced-match@1.0.2`, `balanced-match@4.0.4`, `base64-js@1.5.1`, `binary-extensions@2.3.0`, `bplist-creator@0.1.0`, `bplist-parser@0.3.1`, `brace-expansion@1.1.15`, `brace-expansion@1.1.21`, `brace-expansion@2.1.1`, `brace-expansion@2.1.7`, `brace-expansion@5.0.12`, `braces@3.0.3`, `browserslist@4.29.3`, `buffer-from@1.1.2`, `busboy@1.6.0`, `bytes@3.1.2`, `cac@6.7.14`, `call-bind-apply-helpers@1.0.2`, `callsites@3.1.0`, `camelcase-css@2.0.1`, `camelcase@5.3.1`, `camelcase@6.3.0`, `chai@5.3.3`, `chalk@2.4.2`, `chalk@3.0.0`, `chalk@4.1.2`, `char-regex@1.0.2`, `char-regex@2.0.2`, `check-error@2.1.3`, `chokidar@3.6.0`, `ci-info@2.0.0`, `ci-info@3.9.0`, `ci-info@4.4.0`, `cjs-module-lexer@1.4.3`, `cjs-module-lexer@2.2.1`, `cli-cursor@2.1.0`, `cli-spinners@2.9.2`, `client-only@0.0.1`, `clone@1.0.4`, `clsx@2.0.0`, `clsx@2.1.1`, `co@4.6.0`, `collect-v8-coverage@1.0.3`, `color-convert@1.9.3`, `color-convert@2.0.1`, `color-name@1.1.3`, `color-name@1.1.4`, `color-string@1.9.1`, `color@4.2.3`, `combined-stream@1.0.8`, `commander@12.1.0`, `commander@2.20.3`, `commander@4.1.1`, `commander@7.2.0`, `compressible@2.0.18`, `compression@1.8.2`, `concat-map@0.0.1`, `connect@3.7.0`, `content-type@2.1.0`, `convert-source-map@2.0.0`, `core-js-compat@3.50.0`, `create-jest@29.7.0`, `cross-fetch@3.2.0`, `cross-spawn@7.0.6`, `css-in-js-utils@3.1.0`, `css-tree@1.1.3`, `css.escape@1.5.1`, `cssesc@3.0.0`, `cssom@0.3.8`, `cssom@0.5.0`, `cssstyle@2.3.0`, `cssstyle@4.6.0`, `csstype@3.2.3`, `data-urls@3.0.2`, `data-urls@5.0.0`, `debug@2.6.9`, `debug@3.2.7`, `debug@4.4.3`, `decimal.js@10.6.0`, `decode-uri-component@0.2.2`, `dedent@1.7.2`, `deep-eql@5.0.2`, `deep-is@0.1.4`, `deepmerge@4.3.1`, `defaults@1.0.4`, `delayed-stream@1.0.0`, `depd@2.0.0`, `dequal@2.0.3`, `destroy@1.2.0`, `detect-newline@3.1.0`, `detect-node-es@1.1.0`, `diff-sequences@29.6.3`, `dir-glob@3.0.1`, `dlv@1.1.3`, `dnssd-advertise@1.1.6`, `dom-accessibility-api@0.5.16`, `dom-accessibility-api@0.6.3`, `dom-serializer@2.0.0`, `domexception@4.0.0`, `dunder-proto@1.0.1`, `eastasianwidth@0.2.0`, `ee-first@1.1.1`, `emittery@0.13.1`, `emoji-regex@8.0.0`, `emoji-regex@9.2.2`, `encodeurl@1.0.2`, `encodeurl@2.0.0`, `error-ex@1.3.4`, `error-stack-parser@2.1.4`, `es-define-property@1.0.1`, `es-errors@1.3.0`, `es-module-lexer@1.7.0`, `es-module-lexer@2.3.2`, `es-object-atoms@1.1.2`, `es-set-tostringtag@2.1.0`, `esbuild@0.21.5`, `escalade@3.2.0`, `escape-html@1.0.3`, `escape-string-regexp@1.0.5`, `escape-string-regexp@2.0.0`, `escape-string-regexp@4.0.0`, `eslint@8.57.1`, `estree-walker@3.0.3`, `etag@1.8.1`, `event-target-shim@5.0.1`, `execa@5.1.1`, `exit-x@0.2.2`, `exit@0.1.2`, `expect@29.7.0`, `expect@30.5.2`, `expo-application@57.0.3`, `expo-asset@57.0.18`, `expo-auth-session@57.0.13`, `expo-constants@57.0.20`, `expo-crypto@57.0.3`, `expo-dev-client@57.0.19`, `expo-dev-launcher@57.0.20`, `expo-dev-menu-interface@57.0.0`, `expo-dev-menu@57.0.18`, `expo-document-picker@57.0.3`, `expo-file-system@57.0.7`, `expo-font@57.0.4`, `expo-glass-effect@57.0.4`, `expo-json-utils@57.0.2`, `expo-keep-awake@57.0.2`, `expo-linking@57.0.11`, `expo-manifests@57.0.2`, `expo-modules-autolinking@57.0.13`, `expo-modules-core@57.0.20`, `expo-modules-jsi@57.1.1`, `expo-router@57.0.24`, `expo-secure-store@57.0.4`, `expo-server@57.0.3`, `expo-sharing@57.0.22`, `expo-status-bar@57.0.1`, `expo-symbols@57.0.3`, `expo-updates-interface@57.0.2`, `expo-web-browser@57.0.3`, `expo@57.0.26`, `fast-check@3.23.1`, `fast-check@4.8.0`, `fast-deep-equal@3.1.3`, `fast-glob@3.3.3`, `fast-json-stable-stringify@2.1.0`, `fast-levenshtein@2.0.6`, `fbjs-css-vars@1.0.2`, `fbjs@3.0.5`, `fdir@6.5.0`, `fetch-nodeshim@0.4.10`, `file-entry-cache@6.0.1`, `fill-range@7.1.1`, `filter-obj@1.1.0`, `finalhandler@1.1.2`, `find-up@4.1.0`, `find-up@5.0.0`, `flat-cache@3.2.0`, `flow-enums-runtime@0.0.6`, `form-data@4.0.6`, `fraction.js@4.3.7`, `fresh@0.5.2`, `fsevents@2.3.3`, `function-bind@1.1.2`, `gensync@1.0.0-beta.2`, `get-intrinsic@1.3.0`, `get-nonce@1.0.1`, `get-package-type@0.1.0`, `get-proto@1.0.1`, `get-stream@6.0.1`, `getenv@2.0.0`, `globals@13.24.0`, `globby@11.1.0`, `gopd@1.2.0`, `graphemer@1.4.0`, `graphql@16.14.2`, `has-flag@3.0.0`, `has-flag@4.0.0`, `has-symbols@1.1.0`, `has-tostringtag@1.0.2`, `hasown@2.0.4`, `hermes-compiler@250829098.0.17`, `hermes-estree@0.35.0`, `hermes-estree@0.36.0`, `hermes-parser@0.35.0`, `hermes-parser@0.36.0`, `html-encoding-sniffer@3.0.0`, `html-encoding-sniffer@4.0.0`, `html-escaper@2.0.2`, `http-errors@2.0.1`, `http-proxy-agent@5.0.0`, `http-proxy-agent@7.0.2`, `https-proxy-agent@5.0.1`, `https-proxy-agent@7.0.6`, `iconv-lite@0.6.3`, `ignore@5.3.2`, `import-fresh@3.3.1`, `import-local@3.2.0`, `imurmurhash@0.1.4`, `indent-string@4.0.0`, `inline-style-prefixer@7.0.1`, `invariant@2.2.4`, `is-arrayish@0.2.1`, `is-arrayish@0.3.4`, `is-binary-path@2.1.0`, `is-core-module@2.16.2`, `is-docker@2.2.1`, `is-extglob@2.1.1`, `is-fullwidth-code-point@3.0.0`, `is-generator-fn@2.1.0`, `is-glob@4.0.3`, `is-number@7.0.0`, `is-path-inside@3.0.3`, `is-potential-custom-element-name@1.0.1`, `is-stream@2.0.1`, `is-wsl@2.2.0`, `jest-changed-files@29.7.0`, `jest-changed-files@30.5.1`, `jest-circus@29.7.0`, `jest-circus@30.5.2`, `jest-cli@29.7.0`, `jest-cli@30.5.2`, `jest-config@29.7.0`, `jest-config@30.5.2`, `jest-diff@29.7.0`, `jest-diff@30.5.2`, `jest-docblock@29.7.0`, `jest-docblock@30.5.0`, `jest-each@29.7.0`, `jest-each@30.5.2`, `jest-environment-jsdom@29.7.0`, `jest-environment-node@29.7.0`, `jest-environment-node@30.5.2`, `jest-expo@57.0.4`, `jest-get-type@29.6.3`, `jest-haste-map@29.7.0`, `jest-haste-map@30.5.1`, `jest-leak-detector@29.7.0`, `jest-leak-detector@30.5.1`, `jest-matcher-utils@29.7.0`, `jest-matcher-utils@30.5.2`, `jest-message-util@29.7.0`, `jest-message-util@30.5.1`, `jest-mock@29.7.0`, `jest-mock@30.5.2`, `jest-pnp-resolver@1.2.3`, `jest-regex-util@29.6.3`, `jest-regex-util@30.5.0`, `jest-resolve-dependencies@29.7.0`, `jest-resolve-dependencies@30.5.2`, `jest-resolve@29.7.0`, `jest-resolve@30.5.1`, `jest-runner@29.7.0`, `jest-runner@30.5.2`, `jest-runtime@29.7.0`, `jest-runtime@30.5.2`, `jest-snapshot@29.7.0`, `jest-snapshot@30.5.2`, `jest-util@29.7.0`, `jest-util@30.5.1`, `jest-validate@29.7.0`, `jest-validate@30.5.1`, `jest-watch-select-projects@2.0.0`, `jest-watch-typeahead@2.2.1`, `jest-watcher@29.7.0`, `jest-watcher@30.5.2`, `jest-worker@29.7.0`, `jest-worker@30.5.1`, `jest@29.7.0`, `jest@30.5.2`, `jimp-compact@0.16.1`, `jiti@1.21.7`, `js-tokens@4.0.0`, `js-yaml@3.15.2`, `js-yaml@4.3.0`, `jsdom@20.0.3`, `jsdom@25.0.1`, `jsesc@3.1.0`, `json-buffer@3.0.1`, `json-parse-even-better-errors@2.3.1`, `json-schema-traverse@0.4.1`, `json-stable-stringify-without-jsonify@1.0.1`, `json5@2.2.3`, `keyv@4.5.4`, `kleur@3.0.3`, `lan-network@0.2.1`, `leven@3.1.0`, `levn@0.4.1`, `lilconfig@2.1.0`, `lilconfig@3.1.3`, `lines-and-columns@1.2.4`, `locate-path@5.0.0`, `locate-path@6.0.0`, `lodash.debounce@4.0.8`, `lodash.merge@4.6.2`, `lodash.throttle@4.1.1`, `lodash@4.18.1`, `log-symbols@2.2.0`, `loose-envify@1.4.0`, `loupe@3.2.1`, `lz-string@1.5.0`, `magic-string@0.30.21`, `make-dir@4.0.0`, `math-intrinsics@1.1.0`, `memoize-one@5.2.1`, `memoize-one@6.0.0`, `merge-stream@2.0.0`, `merge2@1.4.1`, `metro-babel-transformer@0.84.5`, `metro-cache-key@0.84.5`, `metro-cache@0.84.5`, `metro-config@0.84.5`, `metro-core@0.84.5`, `metro-file-map@0.84.5`, `metro-minify-terser@0.84.5`, `metro-resolver@0.84.5`, `metro-runtime@0.84.5`, `metro-runtime@0.84.6`, `metro-source-map@0.84.5`, `metro-source-map@0.84.6`, `metro-symbolicate@0.84.5`, `metro-symbolicate@0.84.6`, `metro-transform-plugins@0.84.5`, `metro-transform-worker@0.84.5`, `metro@0.84.5`, `micromatch@4.0.8`, `mime-db@1.52.0`, `mime-db@1.54.0`, `mime-types@2.1.35`, `mime-types@3.0.2`, `mime@1.6.0`, `mimic-fn@1.2.0`, `mimic-fn@2.1.0`, `min-indent@1.0.1`, `mkdirp@1.0.4`, `ms@2.0.0`, `ms@2.1.3`, `multitars@1.0.2`, `mz@2.7.0`, `nanoid@3.3.19`, `napi-postinstall@0.3.4`, `natural-compare@1.4.0`, `negotiator@0.6.3`, `negotiator@0.6.4`, `negotiator@1.1.0`, `next@14.2.35`, `node-addon-api@7.1.1`, `node-fetch@2.7.0`, `node-int64@0.4.0`, `node-releases@2.0.57`, `normalize-path@3.0.0`, `normalize-range@0.1.2`, `npm-run-path@4.0.1`, `nullthrows@1.1.1`, `nwsapi@2.2.24`, `ob1@0.84.5`, `ob1@0.84.6`, `object-assign@4.1.1`, `object-hash@3.0.0`, `on-finished@2.3.0`, `on-finished@2.4.1`, `on-headers@1.1.0`, `onetime@2.0.1`, `onetime@5.1.2`, `open@7.4.2`, `optionator@0.9.4`, `ora@3.4.0`, `p-limit@2.3.0`, `p-limit@3.1.0`, `p-locate@4.1.0`, `p-locate@5.0.0`, `p-try@2.2.0`, `parent-module@1.0.1`, `parse-json@5.2.0`, `parse-png@2.1.0`, `parse5@7.3.0`, `parseurl@1.3.3`, `path-exists@4.0.0`, `path-is-absolute@1.0.1`, `path-key@3.1.1`, `path-parse@1.0.7`, `path-type@4.0.0`, `pathe@1.1.2`, `pathval@2.0.1`, `picomatch@2.3.2`, `picomatch@4.0.4`, `picomatch@4.0.7`, `pify@2.3.0`, `pirates@4.0.7`, `pkg-dir@4.2.0`, `plist@3.1.1`, `pngjs@3.4.0`, `postcss-import@15.1.0`, `postcss-js@4.1.0`, `postcss-load-config@4.0.2`, `postcss-nested@6.2.0`, `postcss-selector-parser@6.1.4`, `postcss-value-parser@4.2.0`, `postcss@8.4.31`, `postcss@8.4.47`, `postcss@8.5.16`, `prelude-ls@1.2.1`, `prettier@3.3.3`, `pretty-format@27.5.1`, `pretty-format@29.7.0`, `pretty-format@30.5.1`, `progress@2.0.3`, `promise@7.3.1`, `promise@8.3.0`, `prompts@2.4.2`, `psl@1.15.0`, `punycode@2.3.1`, `pure-rand@6.1.0`, `pure-rand@7.0.1`, `pure-rand@8.4.1`, `query-string@7.1.3`, `querystringify@2.2.0`, `queue-microtask@1.2.3`, `range-parser@1.2.1`, `react-devtools-core@6.1.5`, `react-dom@18.3.1`, `react-dom@19.2.3`, `react-fast-compare@3.2.2`, `react-freeze@1.0.4`, `react-is@16.13.1`, `react-is@17.0.2`, `react-is@18.3.1`, `react-is@19.3.0`, `react-native-drawer-layout@4.2.11`, `react-native-gesture-handler@2.32.0`, `react-native-is-edge-to-edge@1.3.1`, `react-native-reanimated@4.5.1`, `react-native-safe-area-context@5.7.0`, `react-native-screens@4.26.2`, `react-native-svg@15.15.5`, `react-native-web@0.21.3`, `react-native-worklets@0.10.1`, `react-native@0.86.3`, `react-refresh@0.14.2`, `react-remove-scroll-bar@2.3.8`, `react-remove-scroll@2.7.2`, `react-style-singleton@2.2.3`, `react-test-renderer@19.2.3`, `react@18.3.1`, `react@19.2.3`, `read-cache@1.0.0`, `readdirp@3.6.0`, `redent@3.0.0`, `regenerate-unicode-properties@10.3.0`, `regenerate@1.4.2`, `regenerator-runtime@0.13.11`, `regexpu-core@6.5.2`, `regjsgen@0.8.0`, `require-directory@2.1.1`, `requires-port@1.0.0`, `resolve-cwd@3.0.0`, `resolve-from@4.0.0`, `resolve-from@5.0.0`, `resolve-workspace-root@2.0.1`, `resolve.exports@2.0.3`, `resolve@1.22.12`, `restore-cursor@2.0.0`, `reusify@1.1.0`, `rollup@4.62.2`, `rrweb-cssom@0.7.1`, `rrweb-cssom@0.8.0`, `run-parallel@1.2.0`, `safe-buffer@5.2.1`, `safer-buffer@2.1.2`, `sandbox-cli-detector@0.2.0`, `scheduler@0.23.2`, `scheduler@0.27.0`, `send@0.19.2`, `serialize-error@2.1.0`, `serve-static@1.16.3`, `server-only@0.0.1`, `setimmediate@1.0.5`, `sf-symbols-typescript@2.2.0`, `shallowequal@1.1.0`, `shebang-command@2.0.0`, `shebang-regex@3.0.0`, `shell-quote@1.11.0`, `simple-plist@1.3.1`, `simple-swizzle@0.2.4`, `sisteransi@1.0.5`, `slash@3.0.0`, `slash@5.1.0`, `slugify@1.6.9`, `source-map-support@0.5.13`, `source-map-support@0.5.21`, `split-on-first@1.1.0`, `stack-generator@2.0.10`, `stack-utils@2.0.6`, `stackback@0.0.2`, `stackframe@1.3.4`, `stacktrace-gps@3.1.2`, `stacktrace-js@2.0.2`, `stacktrace-parser@0.1.11`, `standard-navigation@0.0.5`, `statuses@1.5.0`, `statuses@2.0.2`, `std-env@3.10.0`, `streamsearch@1.1.0`, `strict-uri-encode@2.0.0`, `string-length@4.0.2`, `string-length@5.0.1`, `string-width-cjs@4.2.3`, `string-width@4.2.3`, `string-width@5.1.2`, `strip-ansi-cjs@6.0.1`, `strip-ansi@5.2.0`, `strip-ansi@6.0.1`, `strip-ansi@7.2.0`, `strip-bom@4.0.0`, `strip-final-newline@2.0.0`, `strip-indent@3.0.0`, `strip-json-comments@3.1.1`, `structured-headers@0.4.1`, `styled-jsx@5.1.1`, `styleq@0.1.3`, `sucrase@3.35.1`, `supports-color@5.5.0`, `supports-color@7.2.0`, `supports-color@8.1.1`, `supports-hyperlinks@2.3.0`, `supports-preserve-symlinks-flag@1.0.0`, `symbol-tree@3.2.4`, `synckit@0.11.13`, `tailwind-merge@2.5.4`, `tailwindcss@3.4.14`, `terminal-link@2.1.1`, `text-table@0.2.0`, `thenify-all@1.6.0`, `thenify@3.3.1`, `throat@5.0.0`, `tinybench@2.9.0`, `tinyexec@0.3.2`, `tinyglobby@0.2.17`, `tinypool@1.1.1`, `tinyrainbow@1.2.0`, `tinyspy@3.0.2`, `tldts-core@6.1.86`, `tldts@6.1.86`, `to-regex-range@5.0.1`, `toidentifier@1.0.1`, `toqr@0.1.1`, `tr46@0.0.3`, `tr46@3.0.0`, `tr46@5.1.1`, `ts-api-utils@1.4.3`, `turbo@2.10.0`, `type-check@0.4.0`, `type-detect@4.0.8`, `ua-parser-js@1.0.41`, `undici-types@6.19.8`, `unicode-canonical-property-names-ecmascript@2.0.1`, `unicode-match-property-ecmascript@2.0.0`, `unicode-match-property-value-ecmascript@2.2.1`, `unicode-property-aliases-ecmascript@2.2.0`, `universalify@0.2.0`, `unpipe@1.0.0`, `unrs-resolver@1.12.2`, `update-browserslist-db@1.3.3`, `url-parse@1.5.10`, `urql@5.0.3`, `use-callback-ref@1.3.3`, `use-latest-callback@0.2.6`, `use-sidecar@1.1.3`, `util-deprecate@1.0.2`, `utils-merge@1.0.1`, `uuid@7.0.3`, `vary@1.1.2`, `vaul@1.1.2`, `vite-node@2.1.3`, `vite-node@2.1.5`, `vite@5.4.21`, `vitest@2.1.3`, `vitest@2.1.5`, `vlq@1.0.1`, `w3c-xmlserializer@4.0.0`, `w3c-xmlserializer@5.0.0`, `warn-once@0.1.1`, `wcwidth@1.0.1`, `whatwg-encoding@2.0.0`, `whatwg-encoding@3.1.1`, `whatwg-fetch@3.6.20`, `whatwg-mimetype@3.0.0`, `whatwg-mimetype@4.0.0`, `whatwg-url-minimum@0.1.2`, `whatwg-url@11.0.0`, `whatwg-url@14.2.0`, `whatwg-url@5.0.0`, `why-is-node-running@2.3.0`, `wonka@6.3.6`, `word-wrap@1.2.5`, `wrap-ansi-cjs@7.0.0`, `wrap-ansi@7.0.0`, `wrap-ansi@8.1.0`, `ws@7.5.13`, `ws@8.21.0`, `xml2js@0.6.0`, `xmlbuilder@11.0.1`, `xmlbuilder@15.1.1`, `xmlchars@2.2.0`, `yargs@17.7.3`, `yocto-queue@0.1.0`, `zod@3.25.76`

**`ISC`** (51):

`@isaacs/cliui@8.0.2`, `@isaacs/ttlcache@1.4.1`, `@istanbuljs/load-nyc-config@1.1.0`, `@ungap/structured-clone@1.3.2`, `anymatch@3.1.3`, `boolbase@1.0.0`, `cliui@8.0.1`, `electron-to-chromium@1.5.442`, `fastq@1.20.1`, `flatted@3.4.2`, `foreground-child@3.3.1`, `fs.realpath@1.0.0`, `get-caller-file@2.0.5`, `glob-parent@5.1.2`, `glob-parent@6.0.2`, `glob@10.5.0`, `glob@7.2.3`, `graceful-fs@4.2.11`, `hosted-git-info@7.0.2`, `idb@8.0.3`, `inflight@1.0.6`, `inherits@2.0.4`, `isexe@2.0.0`, `lru-cache@10.4.3`, `lru-cache@5.1.1`, `minimatch@3.1.5`, `minimatch@9.0.9`, `npm-package-arg@11.0.3`, `once@1.4.0`, `picocolors@1.1.1`, `proc-log@4.2.0`, `rimraf@3.0.2`, `saxes@6.0.0`, `semver@6.3.1`, `semver@7.8.5`, `setprototypeof@1.2.0`, `siginfo@2.0.0`, `signal-exit@3.0.7`, `signal-exit@4.1.0`, `test-exclude@6.0.0`, `test-exclude@7.0.2`, `v8-to-istanbul@9.3.0`, `validate-npm-package-name@5.0.1`, `which@2.0.2`, `wrappy@1.0.2`, `write-file-atomic@4.0.2`, `write-file-atomic@5.0.1`, `y18n@5.0.8`, `yallist@3.1.1`, `yaml@2.9.0`, `yargs-parser@21.1.1`

**`BSD-3-Clause`** (28):

`@expo/xcpretty@4.4.5`, `@humanwhocodes/object-schema@2.0.3`, `@react-native/debugger-frontend@0.86.3`, `@sinonjs/commons@3.0.1`, `@sinonjs/fake-timers@10.3.0`, `@sinonjs/fake-timers@15.4.0`, `abab@2.0.6`, `babel-plugin-istanbul@6.1.1`, `babel-plugin-istanbul@8.0.0`, `esquery@1.7.0`, `hoist-non-react-statics@3.3.2`, `hyphenate-style-name@1.1.0`, `istanbul-lib-coverage@3.2.2`, `istanbul-lib-instrument@5.2.1`, `istanbul-lib-instrument@6.0.3`, `istanbul-lib-report@3.0.1`, `istanbul-lib-source-maps@4.0.1`, `istanbul-lib-source-maps@5.0.6`, `istanbul-reports@3.2.0`, `makeerror@1.0.12`, `source-map-js@1.2.1`, `source-map@0.5.6`, `source-map@0.5.7`, `source-map@0.6.1`, `sprintf-js@1.0.3`, `tmpl@1.0.5`, `tough-cookie@4.1.4`, `tough-cookie@5.1.2`

**`Apache-2.0`** (27):

`@humanwhocodes/config-array@0.13.0`, `@humanwhocodes/module-importer@1.0.1`, `@swc/counter@0.1.3`, `@swc/helpers@0.5.5`, `aria-query@5.3.0`, `baseline-browser-mapping@2.11.26`, `bser@2.1.1`, `chrome-launcher@0.15.2`, `chromium-edge-launcher@0.3.0`, `class-variance-authority@0.7.0`, `detect-libc@2.1.2`, `didyoumean@1.2.2`, `doctrine@3.0.0`, `eslint-visitor-keys@3.4.3`, `expect-type@1.4.0`, `exponential-backoff@3.1.3`, `fb-watchman@2.0.2`, `human-signals@2.1.0`, `lighthouse-logger@1.4.2`, `marky@1.3.0`, `ts-interface-checker@0.1.13`, `typescript@5.6.3`, `typescript@6.0.3`, `walker@1.0.8`, `xcode@3.0.1`, `xml-name-validator@4.0.0`, `xml-name-validator@5.0.0`

**`BSD-2-Clause`** (23):

`@typescript-eslint/parser@7.18.0`, `@typescript-eslint/typescript-estree@7.18.0`, `css-select@5.2.2`, `css-what@6.2.2`, `domelementtype@2.3.0`, `domhandler@5.0.3`, `domutils@3.2.2`, `entities@4.5.0`, `entities@6.0.1`, `escodegen@2.1.0`, `eslint-scope@7.2.2`, `espree@9.6.1`, `esprima@4.0.1`, `esrecurse@4.3.0`, `estraverse@5.3.0`, `esutils@2.0.3`, `fontfaceobserver@2.3.0`, `nth-check@2.1.1`, `regjsparser@0.13.3`, `terser@5.51.2`, `uri-js@4.4.1`, `webidl-conversions@3.0.1`, `webidl-conversions@7.0.0`

**`Apache-2.0 OR MIT`** (12):

`@tauri-apps/cli-darwin-arm64@2.11.5`, `@tauri-apps/cli-darwin-x64@2.11.5`, `@tauri-apps/cli-linux-arm-gnueabihf@2.11.5`, `@tauri-apps/cli-linux-arm64-gnu@2.11.5`, `@tauri-apps/cli-linux-arm64-musl@2.11.5`, `@tauri-apps/cli-linux-riscv64-gnu@2.11.5`, `@tauri-apps/cli-linux-x64-gnu@2.11.5`, `@tauri-apps/cli-linux-x64-musl@2.11.5`, `@tauri-apps/cli-win32-arm64-msvc@2.11.5`, `@tauri-apps/cli-win32-ia32-msvc@2.11.5`, `@tauri-apps/cli-win32-x64-msvc@2.11.5`, `@tauri-apps/cli@2.11.5`

**`MPL-2.0`** (12):

`lightningcss-android-arm64@1.33.0`, `lightningcss-darwin-arm64@1.33.0`, `lightningcss-darwin-x64@1.33.0`, `lightningcss-freebsd-x64@1.33.0`, `lightningcss-linux-arm-gnueabihf@1.33.0`, `lightningcss-linux-arm64-gnu@1.33.0`, `lightningcss-linux-arm64-musl@1.33.0`, `lightningcss-linux-x64-gnu@1.33.0`, `lightningcss-linux-x64-musl@1.33.0`, `lightningcss-win32-arm64-msvc@1.33.0`, `lightningcss-win32-x64-msvc@1.33.0`, `lightningcss@1.33.0`

**`BlueOak-1.0.0`** (9):

`glob@13.0.6`, `jackspeak@3.4.3`, `lru-cache@11.5.3`, `minimatch@10.2.6`, `minipass@7.1.3`, `package-json-from-dist@1.0.1`, `path-scurry@1.11.1`, `path-scurry@2.0.2`, `sax@1.6.1`

**`(CC0-1.0 OR MIT)`** (3):

`type-fest@0.20.2`, `type-fest@0.21.3`, `type-fest@0.7.1`

**`0BSD`** (2):

`jsc-safe-url@0.2.4`, `tslib@2.8.1`

**`Unlicense`** (2):

`big-integer@1.6.52`, `stream-buffers@2.2.0`

**`(BSD-3-Clause OR GPL-2.0)`** (1):

`node-forge@1.4.0`

**`(Apache-2.0 OR MIT)`** (1):

`fb-dotslash@0.5.8`

**`CC-BY-4.0`** (1):

`caniuse-lite@1.0.30001814`

**`CC0-1.0`** (1):

`mdn-data@2.0.14`

**`MIT AND Apache-2.0`** (1):

`@expo-google-fonts/material-symbols@0.4.48`

**`MIT-0`** (1):

`@csstools/color-helpers@5.1.0`

**`Python-2.0`** (1):

`argparse@2.0.1`

</details>

## Items flagged for owner review

None of these block development; they are the entries a license decision or
release checklist should look at explicitly:

| Item | Where | Why flagged |
|---|---|---|
| `node-forge@1.4.0` — `(BSD-3-Clause OR GPL-2.0)` | npm | Dual-licensed; the BSD option is permissive, but it is the only GPL-family string in the tree. Confirm the BSD option is what we rely on (standard practice) and record it. |
| MPL-2.0 deps — `ascii_utils`, `colored`, `fast_chemail`, `option-ext` (core); `cssparser*`, `dtoa-short`, `selectors` (tauri); `lightningcss-*` platform binaries (npm) | all | Weak, file-level copyleft. Compatible with proprietary use; modified MPL files must stay MPL. No source modifications today — noted only. |
| CDLA-Permissive-2.0 — `webpki-roots@*` | core/tests-container | Data license on the bundled Mozilla root-cert list. Permissive; attribution terms apply. |
| `MIT OR Apache-2.0 OR LGPL-2.1-or-later` (2 crates) | core/tests-container | Permissive options exist; LGPL option not needed. |
| `caniuse-lite@*` — CC-BY-4.0 | npm | Data file (browser-compat list) pulled in via the web build chain; CC-BY is fine for data but is not a code license. |
| `argparse@2.0.1` — Python-2.0 | npm | Legacy license text; permissive in practice, flagging as non-standard. |
| `@finops/*` workspace packages | npm lockfile | Declared `UNLICENSED` (or no field) — these are our own packages; the repo-wide license decision covers them (see `license-decision.md`). |

## Caveats

- License expressions are **upstream-declared metadata**, not verified legal
  findings. Crates declaring `license-file` instead of an SPDX ID would appear
  as `LicenseRef:file:*` — none were found in this inventory.
- The report reflects the lockfiles at the generation commit. Regenerate on
  dependency changes (`cargo fetch --locked` first so new manifests are local).
- `license` fields do not replace reading NOTICE/attribution requirements for
  artifacts we redistribute (desktop bundles embed compiled deps).
