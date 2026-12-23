# S3UI Web

Browse Amazon S3, MinIO, and other S3-compatible storage in your browser. Preview files, download several objects as a ZIP, and share time-limited links. Run S3UI with Docker on Linux AMD64 or ARM64.

![S3UI Web in dark mode with three objects selected for a batch download](https://raw.githubusercontent.com/roussi/s3ui/main/docs/screenshots/web-dark.png)

*Web · Select files in list view, check their details, and download them together.*

![The companion macOS app in light mode showing pinned folders and a grid of studio assets](https://raw.githubusercontent.com/roussi/s3ui/main/docs/screenshots/macos-light.png)

*macOS · Browse the same storage in grid view with the [native desktop app](https://github.com/roussi/s3ui#native-app-on-macos). The Docker image runs the web edition.*

[Source and usage guide](https://github.com/roussi/s3ui) · [Image tags](https://hub.docker.com/r/roussi/s3ui-web/tags) · [Compose file](https://raw.githubusercontent.com/roussi/s3ui/main/compose.registry.yaml) · [Environment template](https://raw.githubusercontent.com/roussi/s3ui/main/s3ui.env.example)

## Run locally

No environment variables are required. Docker selects the architecture automatically. Use `0.1.0` to pin this version or `latest` to follow new releases.

```sh
docker pull roussi/s3ui-web:0.1.0
docker run -d --name s3ui --restart unless-stopped \
  -p 127.0.0.1:8080:8080 \
  -v s3ui-data:/data \
  roussi/s3ui-web:0.1.0

docker logs s3ui
curl -fsS http://127.0.0.1:8080/healthz
```

Open [http://localhost:8080](http://localhost:8080) and choose **Add connection**. An `ok` response from the health check means the server is running. Use **Test connection** in the UI to check S3 access. If port 8080 is in use, publish `-p 127.0.0.1:8082:8080` and open [http://localhost:8082](http://localhost:8082).

## Open a connection at startup

Create `s3ui.env` next to the Compose file or in the directory where you run Docker. You can also copy the [environment template](https://raw.githubusercontent.com/roussi/s3ui/main/s3ui.env.example).

```sh
touch s3ui.env
chmod 600 s3ui.env
```

Use one plain `KEY=value` per line without quotes or an `export` prefix. Choose one example below, replace the placeholders, and remove unused settings. Keep the file out of version control. Anyone with access to the Docker daemon can inspect container environment variables.

### Amazon S3

```dotenv
AWS_ACCESS_KEY_ID=YOUR_ACCESS_KEY
AWS_SECRET_ACCESS_KEY=YOUR_SECRET_KEY
AWS_REGION=eu-west-3
S3UI_S3_BUCKET=my-bucket
S3UI_S3_NAME=Paris archive
```

For temporary credentials, include `AWS_SESSION_TOKEN` and recreate the container when you renew the credentials. Omit `S3UI_S3_BUCKET` to list buckets if your account has permission.

### MinIO and other S3-compatible services

```dotenv
AWS_ACCESS_KEY_ID=YOUR_MINIO_ACCESS_KEY
AWS_SECRET_ACCESS_KEY=YOUR_MINIO_SECRET_KEY
AWS_REGION=us-east-1
S3UI_S3_ENDPOINT=https://minio.example.com
S3UI_S3_PATH_STYLE=true
S3UI_S3_BUCKET=archives
```

Enter the S3 API origin without a bucket or path. Use HTTPS for remote endpoints. For storage on the Docker host, try `http://host.docker.internal:9000`. Inside the container, `localhost` points to the container itself. On Linux, you may need to add `--add-host=host.docker.internal:host-gateway` to `docker run` or `extra_hosts: ["host.docker.internal:host-gateway"]` to the Compose service.

### Start with your environment file

If the first example is running, wait for transfers to finish, then run `docker stop s3ui && docker rm s3ui`. This keeps the named volume. Repeat this step and the following command after editing `s3ui.env`.

```sh
docker run -d --name s3ui --restart unless-stopped \
  --env-file ./s3ui.env \
  -p 127.0.0.1:8080:8080 \
  -v s3ui-data:/data \
  roussi/s3ui-web:0.1.0
```

S3UI opens the environment-managed connection at startup. It keeps this connection in memory and disables editing it in the UI. AWS profiles, SSO, and automatic credential refresh are currently unsupported.

## Run with Docker Compose

With Docker Compose 2.30 or later, save the following as `compose.registry.yaml`. Place the optional `s3ui.env` in the same directory. The `raw` format preserves literal characters such as `$`.

```yaml
services:
  s3ui:
    image: ${S3UI_IMAGE:-roussi/s3ui-web:0.1.0}
    restart: unless-stopped
    ports:
      - "127.0.0.1:${S3UI_PORT:-8080}:8080"
    env_file:
      - path: ./s3ui.env
        required: false
        format: raw
    volumes:
      - s3ui-data:/data

volumes:
  s3ui-data:
```

```sh
docker compose -f compose.registry.yaml pull
docker compose -f compose.registry.yaml up -d
docker compose -f compose.registry.yaml ps
docker compose -f compose.registry.yaml logs --tail 50 s3ui
```

To change the published port or image, put the following settings in Compose’s **`.env`** file or export them in your shell. Use **`s3ui.env`** for the application settings inside the container.

```dotenv
S3UI_PORT=8082
S3UI_IMAGE=roussi/s3ui-web:0.1.0
```

Run `pull` again when changing images, then apply changes with `docker compose -f compose.registry.yaml up -d --force-recreate`. Stop with `docker compose -f compose.registry.yaml down` to keep your profiles. Adding `-v` removes project volumes.

Compose creates a volume per project. To reuse the standalone volume, stop the standalone container and add `name: s3ui-data` under the final `s3ui-data:` entry in the top-level `volumes` section.

## Container environment variables

### S3 connection

Both keys are required once you set either key, a session token, or any of the `S3UI_S3_*` settings below to a nonempty value. Region settings and `AWS_ENDPOINT_URL_S3` alone do not enable a connection.

| Variable | Purpose and default |
| --- | --- |
| `AWS_ACCESS_KEY_ID` | S3 access key ID. |
| `AWS_SECRET_ACCESS_KEY` | Secret for the access key. |
| `AWS_SESSION_TOKEN` | Session token for temporary credentials. |
| `AWS_REGION` | Preferred signing region. |
| `AWS_DEFAULT_REGION` | Fallback if `AWS_REGION` is empty. Defaults to `us-east-1`. |
| `S3UI_S3_NAME` | Connection label. Defaults to `Environment S3`. |
| `S3UI_S3_BUCKET` | Bucket to open directly. Omit to discover buckets. |
| `S3UI_S3_ENDPOINT` | Custom S3 API origin. Takes priority over `AWS_ENDPOINT_URL_S3`. |
| `AWS_ENDPOINT_URL_S3` | Fallback endpoint. Leave both endpoint settings empty for Amazon S3. |
| `S3UI_S3_PATH_STYLE` | Use `true` or `1` for the bucket in the path, `false` or `0` for the subdomain. Defaults to path-style for custom endpoints. The Docker host gateway always uses path-style. |

### Web server

| Variable | Purpose and default |
| --- | --- |
| `S3UI_PASSWORD` | HTTP Basic password for the fixed username `s3ui`. Local access requires no password by default. |
| `S3UI_PASSWORD_FILE` | Path inside the container to a readable, nonempty password file. Overrides `S3UI_PASSWORD`. Omit when no file is mounted. |
| `S3UI_HOST` | Expected HTTP `Host` header, including the port if present, without a scheme or path. Requires a password. Defaults to accepting `localhost`, `127.0.0.1`, and `[::1]`. |
| `S3UI_BIND` | Internal address, default `0.0.0.0:8080`. Keep this default for the published port and health check. |
| `S3UI_DATA_DIR` | Profile directory, default `/data`. An empty value disables persistence. |
| `S3UI_LIVE_RELOAD` | Set to `1` for development live reload. Disabled by default. |

## Remote access and data storage

Keep the published port bound to `127.0.0.1`. For remote access, run an HTTPS reverse proxy on the host, forward the original `Host` header, and add your domain and a strong password to `s3ui.env`.

```dotenv
S3UI_HOST=files.example.com
S3UI_PASSWORD=REPLACE_WITH_A_RANDOM_PASSWORD
```

Open `https://files.example.com` and sign in as `s3ui`. Direct requests with `Host: localhost` now return 403. The `GET /healthz` endpoint remains accessible without authentication.

To use a password file, replace `S3UI_PASSWORD` with `S3UI_PASSWORD_FILE=/run/secrets/s3ui_password` and add `-v "$PWD/s3ui.password:/run/secrets/s3ui_password:ro"` before the image name in `docker run`. The file must be readable by the container user with UID and GID `10001`.

S3UI is a single-user workspace. Everyone who can access the interface can use its connections. Profiles saved in the UI include plaintext credentials in `/data/connections.json`. Protect the volume and its backups. If you bind-mount a host directory at `/data`, grant write access to `10001:10001`.
