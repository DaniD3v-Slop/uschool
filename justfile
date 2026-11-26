# Cargo and npm run in throwaway containers: dependency code (build scripts, proc macros, npm packages) never runs on
# the host, and outside `fetch` and `npm-ci` it runs without network on a read-only source tree.

rust_base := "docker.io/library/rust:1-trixie"
rust := "localhost/slop-evaluate-uschool-rust"
node := "docker.io/library/node:24-trixie-slim"
pg := "docker.io/pgvector/pgvector:0.8.7-pg18-trixie"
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
    podman network exists slop-evaluate-uschool-test || podman network create --internal slop-evaluate-uschool-test
    podman start slop-evaluate-uschool-pg 2>/dev/null || podman run -d --name slop-evaluate-uschool-pg --network slop-evaluate-uschool-test -e POSTGRES_PASSWORD=test --tmpfs /var/lib/postgresql {{pg}}
    until podman exec slop-evaluate-uschool-pg pg_isready -q -U postgres; do sleep 1; done

test *args: test-db
    nice -n 19 podman run --rm --network slop-evaluate-uschool-test {{cargo_volumes}} -e CARGO_NET_OFFLINE=true -e "TEST_DATABASE_URL=host=slop-evaluate-uschool-pg user=postgres password=test" -v {{justfile_directory()}}:/src:ro,Z -w /src {{rust}} cargo test {{args}}

check: (cargo "clippy" "--workspace" "--all-targets" "--" "-D" "warnings") (cargo "fmt" "--all" "--check") (test "--workspace")

# Writes docs/openapi.json from the server and the website's types from it; the generator runs apart from the
# website's packages, which pin a TypeScript it doesn't support yet.
api-types:
    nice -n 19 podman run --rm --network none {{cargo_volumes}} -e CARGO_NET_OFFLINE=true -e OPENAPI_WRITE=1 -v {{justfile_directory()}}:/src:Z -w /src {{rust}} cargo test --test openapi
    nice -n 19 podman run --rm -v {{justfile_directory()}}/docs:/docs:ro,Z -v {{justfile_directory()}}/frontend/web/src/lib:/out:Z {{node}} npx -y openapi-typescript@7.13.0 /docs/openapi.json -o /out/openapi.d.ts

npm-ci:
    nice -n 19 podman run --rm -v slop-evaluate-uschool-node-modules:/src/web/node_modules -v {{justfile_directory()}}/frontend/web:/src/web:Z -w /src/web {{node}} npm ci --ignore-scripts --no-audit --no-fund

web-build:
    mkdir -p frontend/web/dist frontend/web/node_modules
    nice -n 19 podman run --rm --network none -v slop-evaluate-uschool-node-modules:/src/web/node_modules -v {{justfile_directory()}}/frontend/web:/src/web:ro,Z -v {{justfile_directory()}}/frontend/web/dist:/src/web/dist:Z -w /src/web {{node}} npm run build

# The production image, at idle priority on at most 8 cores.
container tag="localhost/uschool":
    nice -n 19 podman build --cpuset-cpus 0-7 -t {{tag}} .

local_image := "localhost/slop-evaluate-uschool"
backups := env("HOME") / "backups/uschool-local"
stamp := `date +%Y%m%d-%H%M%S`

# Dumps the local instance's database and copies its data volume to ~/backups/uschool-local, keeping the last five of
# each. They hold every school login, so the files are private.
backup: local-services
    mkdir -p -m 700 {{backups}}
    podman exec uschool-local-vectors pg_dump -U postgres -Fc postgres > {{backups}}/{{stamp}}.dump
    podman stop --ignore uschool-local
    podman volume export school-local-data -o {{backups}}/{{stamp}}.tar
    podman start uschool-local 2>/dev/null || true
    chmod 600 {{backups}}/2*
    ls -t {{backups}}/2*.dump | tail -n +6 | xargs -r rm
    ls -t {{backups}}/2*.tar | tail -n +6 | xargs -r rm

# The database and the embedder of the local instance; they keep their data across rebuilds.
# Their volumes and the data volume keep the school-local-* names from before the rename.
local-services:
    # The default podman network has no DNS; the internal ones alone resolve no outside names.
    podman network exists uschool-local || podman network create uschool-local
    podman network exists uschool-local-rag || podman network create --internal uschool-local-rag
    podman start uschool-local-vectors 2>/dev/null || podman run -d --name uschool-local-vectors --network uschool-local-rag --memory 1g -e POSTGRES_HOST_AUTH_METHOD=trust -v school-local-vectors:/var/lib/postgresql {{pg}}
    podman start uschool-local-embed 2>/dev/null || nice -n 19 podman run -d --name uschool-local-embed --network uschool-local,uschool-local-rag --cpus 8 --memory 8g -v school-local-models:/data ghcr.io/huggingface/text-embeddings-inference:cpu-1.9 --model-id perplexity-ai/pplx-embed-v1-0.6B --dtype float32 --max-batch-tokens 4096 --max-client-batch-size 32

# Rebuilds the local instance at http://127.0.0.1:8788 on the same data, after a backup.
local: (container local_image) backup
    podman rm -f uschool-local uschool-local-extract
    podman network exists uschool-local-extract || podman network create --internal uschool-local-extract
    podman run -d --name uschool-local-extract --network uschool-local-extract --read-only --cap-drop ALL --security-opt no-new-privileges --memory 512m --entrypoint /uschool-extract {{local_image}}
    podman run -d --name uschool-local --network uschool-local,uschool-local-extract,uschool-local-rag --read-only --cap-drop ALL --security-opt no-new-privileges --memory 512m -p 127.0.0.1:8788:8000 -v school-local-data:/data -e APP_AUTH=none -e SECURE_COOKIES=0 -e PUBLIC_URL=http://127.0.0.1:8788 -e EXTRACT_URL=http://uschool-local-extract:8001 -e EMBED_URL=http://uschool-local-embed -e DATABASE_URL=postgres://postgres@uschool-local-vectors/postgres {{local_image}}
