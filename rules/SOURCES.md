# Upstream Catalog Sources & Licenses

Generated: `2026-12-26T06:35:09Z` — **31,947** verified, permissively licensed error/diagnostic/lint entries across **16 modular TOML files** in `rules/catalog/` (3.61 MB total).

## Per-File Breakdown

| File | Entries | Size (KB) |
|---|---:|---:|
| `rules/catalog/c_cpp.toml` | 5,996 | 713.0 |
| `rules/catalog/csharp.toml` | 5,079 | 699.4 |
| `rules/catalog/typescript.toml` | 4,601 | 478.0 |
| `rules/catalog/swift.toml` | 4,539 | 488.7 |
| `rules/catalog/python.toml` | 2,056 | 217.1 |
| `rules/catalog/security_tls.toml` | 1,817 | 145.8 |
| `rules/catalog/rust.toml` | 1,572 | 174.9 |
| `rules/catalog/web_frameworks.toml` | 1,510 | 184.5 |
| `rules/catalog/dart.toml` | 1,389 | 259.6 |
| `rules/catalog/database.toml` | 1,067 | 92.0 |
| `rules/catalog/jvm.toml` | 654 | 86.7 |
| `rules/catalog/ruby.toml` | 613 | 54.8 |
| `rules/catalog/system_net_cloud.toml` | 456 | 32.6 |
| `rules/catalog/go.toml` | 413 | 53.5 |
| `rules/catalog/css_web.toml` | 153 | 15.9 |
| `rules/catalog/elixir.toml` | 32 | 2.6 |

## Upstream Sources

| File | Section | Source | Entries | License | Reference |
|---|---|---|---:|---|---|
| `c_cpp.toml` | `c_cpp` | LLVM/Clang TableGen (13 Diagnostic*Kinds.td files) | 5,996 | Apache-2.0 WITH LLVM-exception | https://github.com/llvm/llvm-project/tree/main/clang/include/clang/Basic |
| `swift.toml` | `swift` | Swift compiler Diagnostics*.def (10 files) | 4,539 | Apache-2.0 WITH Runtime-library-exception | https://github.com/swiftlang/swift/tree/main/include/swift/AST |
| `csharp.toml` | `csharp` | .NET Roslyn CSharpResources.resx (ERR/WRN/FTL) | 2,364 | MIT | https://github.com/dotnet/roslyn/blob/main/src/Compilers/CSharp/Portable/CSharpResources.resx |
| `csharp.toml` | `csharp` | .NET Roslyn VBResources.resx (ERR/WRN/FTL) | 1,704 | MIT | https://github.com/dotnet/roslyn/blob/main/src/Compilers/VisualBasic/Portable/VBResources.resx |
| `csharp.toml` | `csharp` | .NET Roslyn CodeAnalysisResources.resx | 13 | MIT | https://github.com/dotnet/roslyn/blob/main/src/Compilers/Core/Portable/CodeAnalysisResources.resx |
| `csharp.toml` | `csharp` | .NET Roslyn Analyzers MicrosoftNetCoreAnalyzersResources.resx | 618 | MIT | https://github.com/dotnet/roslyn-analyzers |
| `csharp.toml` | `csharp` | .NET Roslyn Analyzers MicrosoftCodeQualityAnalyzersResources.resx | 380 | MIT | https://github.com/dotnet/roslyn-analyzers |
| `dart.toml` | `dart` | Dart SDK analyzer, front_end & linter messages.yaml | 1,389 | BSD-3-Clause | https://github.com/dart-lang/sdk/blob/main/pkg/analyzer/messages.yaml |
| `typescript.toml` | `typescript` | TypeScript 5.9 diagnosticMessages.json | 2,121 | Apache-2.0 | https://github.com/microsoft/TypeScript/blob/release-5.9/src/compiler/diagnosticMessages.json |
| `typescript.toml` | `typescript` | Node.js ERR_* error codes | 438 | MIT | https://github.com/nodejs/node/blob/main/doc/api/errors.md |
| `typescript.toml` | `typescript` | ESLint core rules | 312 | MIT | https://eslint.org/docs/latest/rules/ |
| `typescript.toml` | `typescript` | Biome lint rules | 903 | MIT OR Apache-2.0 | https://biomejs.dev/linter/rules/ |
| `typescript.toml` | `typescript` | Oxlint rules (oxc) | 827 | MIT | https://oxc.rs/docs/guide/usage/linter/rules.html |
| `css_web.toml` | `typescript` | Stylelint CSS rules | 153 | MIT | https://stylelint.io/user-guide/rules/ |
| `rust.toml` | `rust` | rustc E0xxx error codes (local rustc --explain) | 513 | MIT OR Apache-2.0 | https://github.com/rust-lang/rust/tree/main/compiler/rustc_error_codes |
| `rust.toml` | `rust` | rustc + Clippy lints (local -W help) | 1,059 | MIT OR Apache-2.0 | https://github.com/rust-lang/rust-clippy |
| `python.toml` | `python` | Ruff lint/error rules | 973 | MIT | https://docs.astral.sh/ruff/rules/ |
| `python.toml` | `python` | Mypy type error codes | 79 | MIT | https://github.com/python/mypy/blob/master/docs/source/error_code_list.rst |
| `python.toml` | `python` | Microsoft Pyright diagnostic strings | 675 | MIT | https://github.com/microsoft/pyright/blob/main/packages/pyright-internal/src/localization/package.nls.en-us.json |
| `ruby.toml` | `ruby` | RuboCop cops (default.yml) | 613 | MIT | https://github.com/rubocop/rubocop/blob/master/config/default.yml |
| `jvm.toml` | `jvm` | Google Error Prone bug patterns | 654 | Apache-2.0 | https://errorprone.info/bugpatterns |
| `go.toml` | `go` | Go go/types error codes | 145 | BSD-3-Clause | https://github.com/golang/go/blob/master/src/internal/types/errors/codes.go |
| `go.toml` | `go` | Go Staticcheck checks | 160 | MIT | https://staticcheck.dev/docs/checks/ |
| `go.toml` | `go` | Go revive linter rules | 108 | MIT | https://github.com/mgechev/revive/blob/master/RULES_DESCRIPTIONS.md |
| `database.toml` | `global` | PostgreSQL SQLSTATE errcodes.txt | 263 | PostgreSQL License | https://github.com/postgres/postgres/blob/master/src/backend/utils/errcodes.txt |
| `database.toml` | `global` | ClickHouse ErrorCodes.cpp | 696 | Apache-2.0 | https://github.com/ClickHouse/ClickHouse/blob/master/src/Common/ErrorCodes.cpp |
| `database.toml` | `global` | SQLite result/extended error codes | 108 | Public Domain | https://github.com/sqlite/sqlite/blob/master/src/sqlite.h.in |
| `security_tls.toml` | `global` | OpenSSL crypto/err/openssl.txt reason codes | 1,817 | Apache-2.0 | https://github.com/openssl/openssl/blob/master/crypto/err/openssl.txt |
| `system_net_cloud.toml` | `global` | cURL CURLE_* error codes | 101 | curl License | https://github.com/curl/curl/blob/master/include/curl/curl.h |
| `system_net_cloud.toml` | `global` | Kubernetes API StatusReason + kubelet Pod states | 31 | Apache-2.0 | https://github.com/kubernetes/apimachinery/blob/master/pkg/api/errors/errors.go |
| `system_net_cloud.toml` | `global` | Linux POSIX errno + BSD sysexits.h | 150 | POSIX / BSD | https://man7.org/linux/man-pages/man3/errno.3.html |
| `system_net_cloud.toml` | `global` | IETF RFC 9110 HTTP status & Unix/Container exit codes | 57 | IETF / POSIX standard | https://www.rfc-editor.org/rfc/rfc9110.html |
| `system_net_cloud.toml` | `global` | Godot Engine error_list.h | 48 | MIT | https://github.com/godotengine/godot/blob/master/core/error/error_list.h |
| `system_net_cloud.toml` | `global` | markdownlint MDxxx rules | 53 | MIT | https://github.com/DavidAnson/markdownlint/blob/main/doc/Rules.md |
| `system_net_cloud.toml` | `global` | gRPC status codes | 16 | Apache-2.0 | https://github.com/grpc/grpc/blob/master/include/grpc/status.h |
| `web_frameworks.toml` | `typescript` | React minified error codes (codes.json) | 609 | MIT | https://github.com/facebook/react/blob/main/scripts/error-codes/codes.json |
| `web_frameworks.toml` | `typescript` | Next.js official error slugs (errors/*.mdx) | 268 | MIT | https://github.com/vercel/next.js/tree/canary/errors |
| `web_frameworks.toml` | `typescript` | Angular runtime error codes (NG0xxx) | 216 | MIT | https://github.com/angular/angular/tree/main/packages |
| `web_frameworks.toml` | `typescript` | Vue 3 compiler & runtime error codes | 68 | MIT | https://github.com/vuejs/core |
| `web_frameworks.toml` | `typescript` | Svelte 5 compiler/client/server errors & warnings | 349 | MIT | https://github.com/sveltejs/svelte/tree/main/packages/svelte/messages |
| `python.toml` | `python` | Django system check framework IDs | 329 | BSD-3-Clause | https://github.com/django/django/blob/main/docs/ref/checks.txt |
| `elixir.toml` | `elixir` | Elixir standard exceptions (exception.ex) | 32 | Apache-2.0 | https://github.com/elixir-lang/elixir/blob/main/lib/elixir/lib/exception.ex |

## Intentionally Excluded (Copyleft / Non-Permissive)
- MariaDB / MySQL `errmsg-utf8.txt` (GPL-2.0)
- GCC `.opt` diagnostic text (GPL-3.0)
- ShellCheck rule descriptions (GPL-3.0)
- Pylint messages (GPL-2.0)
- Checkstyle rules (LGPL-2.1)
- MongoDB error codes (SSPL)
