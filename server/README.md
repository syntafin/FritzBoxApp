# FritzBoxApp 24/7 Collector Server (Synology NAS / Docker)

This lightweight Rust server (about 15–25 MB of RAM) collects statistics from your FRITZ!Box around the clock, even when your PC is turned off:

- **Traffic and data usage** every five seconds
- **Device online time and presence** every 60 seconds
- **Smart Home readings** such as temperature and power in watts every two minutes
- **DSL line diagnostics** including SNR, attenuation, and errors every five minutes

## Set up on a Synology NAS (Container Manager)

1. Copy the repository to your NAS, for example to `/volume1/docker/fritzbox-app`.
2. In the root `docker-compose.yml`, set the connection details: `FRITZ_HOST`, `FRITZ_USER`, and `FRITZ_PASSWORD`. `API_TOKEN` is optional.
   - **Password containing a dollar sign:** Docker Compose treats `$` as a variable marker. Write `$$` in `docker-compose.yml` for each literal dollar sign; for example, `abc$$123` represents `abc$123`.
3. In Synology **Container Manager**, open **Project → Create**, select the repository's root folder (for example, `/volume1/docker/fritzbox-app`, which contains `docker-compose.yml` with `context: .` and `dockerfile: server/Dockerfile`), and start the project.
   - Alternatively, connect over SSH and run: `cd /volume1/docker/fritzbox-app && docker compose up -d --build`
4. Open `http://<NAS-IP>:8787/api/health` in a browser. A healthy server returns a response similar to `{"ok":true,...}`.
5. In the FritzBoxApp desktop application, open **Connection → 24/7 statistics server (Synology NAS)**, enter `http://<NAS-IP>:8787` and, if configured, the `API_TOKEN`. Then select **Test server** and **Save settings**.
