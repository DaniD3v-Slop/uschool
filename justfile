# Cargo and npm run in throwaway containers: dependency code (build scripts, proc macros, npm packages) never runs on
# the host, and outside `fetch` and `npm-ci` it runs without network on a read-only source tree.

rust_base := "docker.io/library/rust:1-trixie"
rust := "localhost/slop-evaluate-uschool-rust"
node := "docker.io/library/node:24-trixie-slim"
pg := "docker.io/pgvector/pgvector:0.8.7-pg18-trixie"
xberg := "ghcr.io/xberg-io/xberg:1.5.4-core@sha256:36b2612f5c17a62430d5b240ab1ee3b939c76f6a1ceea1c79cb06bbf69798a8b"
cargo_volumes := "-v slop-evaluate-uschool-cargo:/usr/local/cargo/registry -v slop-evaluate-uschool-target:/target -e CARGO_TARGET_DIR=/target -e CARGO_BUILD_JOBS=8"

# The Rust image with clippy and rustfmt.
image:
    printf 'FROM {{rust_base}}\nRUN rustup component add clippy rustfmt\n' | podman build -q -t {{rust}} -

# Cargo with network and a writable tree: add, update, fetch.
fetch *args="fetch":
    nice -n 19 podman run --rm {{cargo_volumes}} -v {{justfile_directory()}}:/src:Z -w /src {{rust}} cargo {{args}}

# Cargo offline on a read-only tree: build, test, clippy.
cargo *args:
    nice -n 19 podman run --rm --network none {{cargo_volumes}} -e CARGO_NET_OFFLINE=true -v {{justfile_directory()}}:/src:ro,Z -w /src {{rust}} cargo {{args}}

# Cargo offline with a writable tree, for `fmt`.
cargo-rw *args:
    nice -n 19 podman run --rm --network none {{cargo_volumes}} -e CARGO_NET_OFFLINE=true -v {{justfile_directory()}}:/src:Z -w /src {{rust}} cargo {{args}}

# A throwaway Postgres with pgvector for the tests, on a network without internet.
test-db:
    podman network exists uschool-test || podman network create --internal uschool-test
    podman start uschool-test-postgres 2>/dev/null || podman run -d --name uschool-test-postgres --network uschool-test -e POSTGRES_PASSWORD=test --tmpfs /var/lib/postgresql {{pg}} -c max_connections=500
    until podman exec uschool-test-postgres pg_isready -q -U postgres; do sleep 1; done

test_db := "TEST_DATABASE_URL=host=uschool-test-postgres user=postgres password=test"

test *args: test-db
    nice -n 19 podman run --rm --network uschool-test {{cargo_volumes}} -e CARGO_NET_OFFLINE=true -e "{{test_db}}" -v {{justfile_directory()}}:/src:ro,Z -w /src {{rust}} cargo test {{args}}

check: (cargo "clippy" "--workspace" "--all-targets" "--" "-D" "warnings") (cargo "fmt" "--all" "--check") (test "--workspace")

# Writes docs/openapi.json from the server and the website's types from it; the generator runs apart from the
# website's packages, which pin a TypeScript it doesn't support yet.
api-types: test-db
    nice -n 19 podman run --rm --network uschool-test {{cargo_volumes}} -e CARGO_NET_OFFLINE=true -e "{{test_db}}" -e OPENAPI_WRITE=1 -v {{justfile_directory()}}:/src:Z -w /src {{rust}} cargo test --test openapi
    nice -n 19 podman run --rm -v {{justfile_directory()}}/docs:/docs:ro,Z -v {{justfile_directory()}}/frontend/web/src/lib:/out:Z {{node}} npx -y openapi-typescript@7.13.0 /docs/openapi.json -o /out/openapi.d.ts

npm-ci:
    nice -n 19 podman run --rm -v slop-evaluate-uschool-node-modules:/src/web/node_modules -v {{justfile_directory()}}/frontend/web:/src/web:Z -w /src/web {{node}} npm ci --ignore-scripts --no-audit --no-fund

web-build:
    mkdir -p frontend/web/dist frontend/web/node_modules
    nice -n 19 podman run --rm --network none -v slop-evaluate-uschool-node-modules:/src/web/node_modules -v {{justfile_directory()}}/frontend/web:/src/web:ro,Z -v {{justfile_directory()}}/frontend/web/dist:/src/web/dist:Z -w /src/web {{node}} npm run build

# The website with live reload at http://127.0.0.1:5173, on the local instance's API.
web-dev:
    nice -n 19 podman run --rm --name uschool-web-dev --network host -e SCHOOL_API=http://127.0.0.1:8788 -v slop-evaluate-uschool-node-modules:/src/web/node_modules -v {{justfile_directory()}}/frontend/web:/src/web:ro,Z -w /src/web {{node}} npx vite --host 127.0.0.1

# The production image, at idle priority on at most 8 cores.
container tag="localhost/uschool":
    nice -n 19 podman build --cpuset-cpus 0-7 -t {{tag}} .

local_image := "localhost/slop-evaluate-uschool"
backups := env("HOME") / "backups/uschool-local"
stamp := `date +%Y%m%d-%H%M%S`

# The OpenAI-compatible embedder the local instance searches with, as its base URL with `/v1`; without one it
# searches by words.
embed_url := env("EMBED_URL", "")
embed_model := env("EMBED_MODEL", "perplexity-ai/pplx-embed-v1-0.6B")

# Dumps the local instance's database and copies its data volume to ~/backups/uschool-local, keeping the last five of
# each. They hold every school login, so the files are private.
backup: local-services
    mkdir -p -m 700 {{backups}}
    # A failed backup leaves only a `.part` file, which the rotation below doesn't count.
    podman exec uschool-local-postgres pg_dump -U postgres -Fc postgres > {{backups}}/{{stamp}}.dump.part
    mv {{backups}}/{{stamp}}.dump.part {{backups}}/{{stamp}}.dump
    podman stop --ignore uschool-local
    podman volume export school-local-data -o {{backups}}/{{stamp}}.tar.part; s=$?; podman start uschool-local 2>/dev/null; [ $s = 0 ] && mv {{backups}}/{{stamp}}.tar.part {{backups}}/{{stamp}}.tar
    chmod 600 {{backups}}/2*
    ls -t {{backups}}/2*.dump | tail -n +6 | xargs -r rm
    ls -t {{backups}}/2*.tar | tail -n +6 | xargs -r rm

# The database of the local instance; it keeps its data across rebuilds.
# Its volume and the data volume keep the school-local-* names from before the rename.
# A consent page link of `local` for a new test client; it works once, within ten minutes.
consent-link:
    #!/usr/bin/env bash
    set -euo pipefail
    jar=$(mktemp)
    trap 'rm "$jar"' EXIT
    curl -sf -c "$jar" -o /dev/null -L http://127.0.0.1:8788/auth/login
    client=$(curl -sf http://127.0.0.1:8788/oauth/register -H 'Content-Type: application/json' -d '{"client_name": "Claude Desktop", "redirect_uris": ["http://127.0.0.1:33418/callback"]}' | sed -E 's/.*"client_id":"([^"]+)".*/\1/')
    curl -sf -b "$jar" -o /dev/null -w '%{redirect_url}\n' "http://127.0.0.1:8788/oauth/authorize?response_type=code&client_id=$client&redirect_uri=http%3A%2F%2F127.0.0.1%3A33418%2Fcallback&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256"

local-services:
    # The default podman network has no DNS; the internal ones alone resolve no outside names.
    podman network exists uschool-local || podman network create uschool-local
    podman network exists uschool-local-rag || podman network create --internal uschool-local-rag
    podman start uschool-local-postgres 2>/dev/null || podman run -d --name uschool-local-postgres --network uschool-local-rag --memory 1g -e POSTGRES_HOST_AUTH_METHOD=trust -v school-local-vectors:/var/lib/postgresql {{pg}}
    until podman exec uschool-local-postgres pg_isready -q -U postgres; do sleep 1; done

# Rebuilds the local instance at http://127.0.0.1:8788 on the same data.
local: (container local_image) local-services
    podman rm -f uschool-local uschool-local-extract
    podman network exists uschool-local-extract || podman network create --internal uschool-local-extract
    podman run -d --name uschool-local-extract --network uschool-local-extract --read-only --cap-drop ALL --security-opt no-new-privileges --memory 1g -e XBERG_API_TOKEN=local {{xberg}}
    podman run -d --name uschool-local --network uschool-local,uschool-local-extract,uschool-local-rag --read-only --cap-drop ALL --security-opt no-new-privileges --memory 512m -p 127.0.0.1:8788:8000 -v school-local-data:/data -e APP_AUTH=none -e SECURE_COOKIES=0 -e PUBLIC_URL=http://127.0.0.1:8788 -e EXTRACT_URL=http://uschool-local-extract:8000 -e EXTRACT_TOKEN=local {{ if embed_url != "" { "-e EMBED_URL=" + embed_url + " -e EMBED_MODEL=" + embed_model } else { "" } }} -e DATABASE_URL=postgres://postgres@uschool-local-postgres/postgres {{local_image}}

android_image := "localhost/slop-evaluate-uschool-android"
android_run := "nice -n 19 podman run --rm -v slop-evaluate-uschool-gradle:/gradle -v slop-evaluate-uschool-android-home:/root/.android -v " + justfile_directory() / "android" + ":/src:O -w /src"

# The Android SDK and Gradle image.
android-image:
    nice -n 19 podman build -t {{android_image}} android

# Gradle with network, to fill its cache: a build whose output is thrown away.
android-fetch:
    {{android_run}} {{android_image}} gradle --no-daemon -q assembleRelease

# The release APK to android/out/uschool.apk, offline. The signing key lives in a volume, so updates install over
# each other.
android-build:
    mkdir -p android/out
    {{android_run}} --network none -v {{justfile_directory()}}/android/out:/out:Z {{android_image}} sh -c 'gradle --no-daemon -q --offline assembleRelease && cp app/build/outputs/apk/release/app-release.apk /out/uschool.apk'
