# 自建中继

中继让手机在任何网络下都能连到你的电脑。电脑和手机都主动连向中继。会话内容在两端之间端到端加密，中继解不开。手机推送需要单独启用。

有两种跑法：

- **放在公网服务器上**，手机在任何网络下都能连。要准备一台有公网 IP 的机器、一个指向它的域名、Docker，从下一节开始看。
- **放在自己的电脑上，走局域网或 Tailscale**。不用服务器、域名和 Docker，但手机要能访问到这台电脑的地址才连得上，见[只走局域网或 Tailscale](#只走局域网或-tailscale)。

## 一条命令（机器上还没有网站时）

在服务器上准备好 Git、curl 和带 Compose 的 Docker。将域名指向服务器，确认 80 和 443 端口空闲且对外开放。把下面的 `relay.example.com` 换成自己的域名，不带 `https://`。请单独检出主线，v0.1.10 标签里还没有这个脚本。

```sh
git clone https://github.com/majiayu000/fibo && cd fibo && sh packaging/relay/up.sh relay.example.com
```

它编出中继，用 Caddy 申请并续期证书，等 `/healthz` 通了再打印要填进 Fibo 的地址和密钥，然后直接看[第 3 步](#3-在-fibo-里填两个值)。第一次要编译，小机器会慢一些。

- 密钥只在第一次生成，存在 `packaging/relay/relay.env`，不进 git。备份这个文件；丢了就要在每台电脑上重填新密钥。
- 升级：`git pull && sh packaging/relay/up.sh`，域名和密钥照旧。
- 停掉：`docker compose --env-file packaging/relay/relay.env -f packaging/relay/compose.yaml down`。
- 原来按下面的步骤手动部署过的，先写好 `relay.env`（`RELAY_DOMAIN=` 和 `RELAY_REGISTRATION_KEY=` 两行，用原来的密钥），再停掉旧容器和旧代理，否则会换成新密钥。

机器上已经有 nginx 或 Caddy 时，用下面的手动步骤。

## 1. 启动中继

```sh
git clone https://github.com/majiayu000/fibo && cd fibo &&
docker build -f crates/fibo-relay/Dockerfile -t fibo-relay . &&
key="$(openssl rand -hex 24)" && test -n "$key" &&
docker run -d --name fibo-relay --restart unless-stopped \
  --log-opt max-size=20m --log-opt max-file=10 \
  -p 127.0.0.1:8787:8787 \
  -e RELAY_REGISTRATION_KEY="$key" \
  -e RELAY_TRUST_PROXY=1 \
  fibo-relay &&
docker exec fibo-relay printenv RELAY_REGISTRATION_KEY   # 记下这个密钥，第 3 步要填
```

- 端口只开在 `127.0.0.1`，外面由第 2 步的 HTTPS 代理接进来。`RELAY_TRUST_PROXY=1` 让中继按代理转来的真实 IP 限流；端口直接暴露在公网时不要设它，否则别人能伪造 IP 绕过限流。
- 注册密钥决定哪些电脑能挂到这个中继上，手机不需要它。不设密钥时谁都能挂，只适合内网试用。
- 不想用 Docker 时，按[只走局域网或 Tailscale](#只走局域网或-tailscale)第 2 步编译，然后运行 `target/release/fibo-relay --listen 127.0.0.1:8787 --key <密钥>`。CI 每次也会产出一份 Linux x86_64 的二进制，在 Actions 页面的 `fibo-relay-linux-x86_64` 里。

## 2. 加上 HTTPS

中继本身只说明文 HTTP 和 WebSocket，证书由前面的代理负责。

Caddy（会自动申请证书，也会自动转发 WebSocket）：

```
relay.example.com {
    reverse_proxy 127.0.0.1:8787
}
```

nginx 要自己写 WebSocket 升级，并把读超时调长（电脑和手机会长时间连着）：

```
location / {
    proxy_pass http://127.0.0.1:8787;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
    proxy_set_header X-Real-IP $remote_addr;
    proxy_read_timeout 1h;
    access_log off;
}
```

**别让代理记下手机的地址。** 手机连的路径 `/c/<路由码>/…` 里带着它的路由码，访问日志记下它，看得到日志的人就能反复占用这台电脑的连接名额（通信内容仍然读不到）。nginx 在这个 `location` 里加 `access_log off;`；Caddy 默认不写访问日志，打开过 `log` 的话把它去掉。电脑连的 `/agent` 从 11-09 起不再带任何凭据。

检查：`curl https://relay.example.com/healthz` 应该返回 `"ok":true`，以及 `"protocol":3` 或更高。

## 3. 在 Fibo 里填两个值

打开 设置 › 手机与远程：

| 设置 | 填什么 |
|---|---|
| 中继地址 | `https://relay.example.com` |
| 中继密钥 | 第 1 步记下的注册密钥 |

启用后等到「中继已连上」，再用手机扫码，见 [Android 安装与配对](../phone-app/install.md)。命令行也可以：`fibo remote --enable --relay https://relay.example.com --relay-key <密钥>`。

## 两台中继（国内外各一台）

电脑可以同时挂在两台中继上。手机并行连接，先完成应用问候、订阅事件并取到会话列表的一路接管。一路无法提供首屏时，可用的一路仍能接管。确认配对时，手机收到宿主接受应用协议的回复后才保存新凭据。做法见 [2026-11-26 的决定](../decisions/2026-11-26-two-relays.md)。

打开 设置 › 手机与远程，在「备用中继」填第二台的地址，「备用中继的密钥」填它的注册密钥，点保存。清空「备用中继」再保存就去掉它。

命令行也可以：

```sh
fibo remote --enable --relay https://<国内中继> --relay-key <密钥> \
  --also https://<海外中继> --also-key <它的密钥>
fibo remote --status        # 第二行「同时挂在 …」；哪台没连上会写出来
fibo remote --enable --relay https://<国内中继> --also ""   # 去掉第二台
```

- 之后配对的手机，二维码里会带上第二台中继；已经配对的手机，下次连上时会从电脑那里学到。
- 更换中继时，手机保存新地址后还会实际连接一条保留的线路。暂时连不到任何保留线路的配对继续使用旧中继，宿主仍把它列为待确认。
- 两台中继各用各的注册密钥。一台拒绝了这台电脑，只停那一台。

## 只走局域网或 Tailscale

中继可以直接跑在装了 Fibo 的这台电脑上，或者家里另一台一直开着的机器上。让它监听一个手机能访问到的地址，在 Fibo 里用 `http://` 填这个地址。

1. 找到地址。局域网用电脑自己的地址，例如 `192.168.1.20`（macOS：`ipconfig getifaddr en0`）。电脑和手机都装了 Tailscale 时，用 `tailscale ip -4` 打印的地址，例如 `100.101.102.103`。
2. 准备 Git、Rust 和 OpenSSL。在专门为中继克隆的目录里，`printf` 会改写 `Cargo.toml`，只保留中继需要的包。把下面的 `192.168.1.20` 换成上一步的地址。

   ```sh
   git clone --depth 1 https://github.com/majiayu000/fibo fibo-relay && cd fibo-relay &&
   printf '[workspace]\nresolver = "2"\nmembers = ["crates/fibo-core/types", "crates/fibo-remote", "crates/fibo-relay"]\n' > Cargo.toml &&
   cargo build --release -p fibo-relay &&
   (test -e ~/.fibo-relay-key || (umask 077; openssl rand -hex 24 > ~/.fibo-relay-key)) &&
   key="$(cat ~/.fibo-relay-key)" && test -n "$key" && RELAY_REGISTRATION_KEY="$key" target/release/fibo-relay --listen 192.168.1.20:8787
   ```

   备份 `~/.fibo-relay-key`。关掉终端后中继会停止，再次启动时在 `fibo-relay` 目录里只执行最后一行，沿用原密钥。想开机自动运行，用 launchd 或 systemd 启动它。
3. 在同一网络的另一台设备上运行 `curl http://192.168.1.20:8787/healthz`，应该返回 `"ok":true`。不通就在电脑的防火墙里放行 `fibo-relay`。
4. 在 **设置 › 手机与远程** 里，中继地址填 `http://192.168.1.20:8787`，中继密钥填 `~/.fibo-relay-key` 里的那一串，再按[第 3 步](#3-在-fibo-里填两个值)配对手机。`http://` 要写上，不写会当成 `https://`。

要知道的限制：

- **离开这个网络就断开。** 填局域网地址，只有在这个网络里能连；填 Tailscale 地址，两端的 Tailscale 都连着时才能连。想在外面也能用，把公网中继填进「备用中继」。
- **地址写在配对里。** 电脑换了 IP，用旧地址配对的手机就找不到它。在路由器上给电脑固定地址；Tailscale 的地址一般不变。
- **安卓允许 `http://`。iPhone 允许局域网地址，但用 `http://` 连 Tailscale 地址没有验证过**，iOS 可能会拦。
- **会话内容照样端到端加密**，和公网中继一样。`http://` 会让同一网络里的人看到元数据：双方地址、连接时间、流量大小、手机的路由码，以及电脑连上中继时发的注册密钥。走 Tailscale 时，这部分也由 Tailscale 加密。和不信任的人共用网络时，请用 Tailscale 或 HTTPS。
- **没有手机推送。** 推送只经 `https://` 中继发。
- 不要在路由器上把这个端口转发到公网。要从外面连，用上面带 HTTPS 的公网做法。

## 升级

```sh
cd fibo && git pull
docker build -f crates/fibo-relay/Dockerfile -t fibo-relay .
docker rm -f fibo-relay   # 然后用第 1 步同样的 docker run 启动，填同一个密钥
```

中继不存东西，重启后电脑会自己连回来，已配对的手机不受影响。

11-13 之前照这份文档部署的，容器和镜像叫 `mooring-relay`：删旧容器要用 `docker rm -f mooring-relay`，否则新容器会因为端口被占起不来。

这台 Fibo 需要协议 3 以上的中继。中继太旧时，App 会显示「中继版本太旧（协议 N，这台 Fibo 要 3 以上）：请中继的维护者升级它」，之后每 5 分钟再试一次。升级后不想等，就在 设置 › 手机与远程 点「重新连接」。注册密钥不对时也是这样。中继的版本可以用 `docker exec fibo-relay fibo-relay --version` 查看。

## 中继能看到什么

- 看不到：终端画面、你打的字、审批内容。这些都在电脑和手机之间加密，握手不通过就断开，不会退回明文。
- 看得到：电脑和手机的 IP、每台手机的路由码哈希、连接时间和流量大小。
- 选择接收手机推送后，中继还会收到 Expo 令牌、项目编号、语言、事件类别和短期随机编号及其校验值。中继用预设文案通过 Expo 代发，通知中不放命令、文件路径、会话名或审批凭据。

## 按需启用手机推送

普通中继无需设置推送。自建或托管中继都可以启用。只让可信电脑持有注册密钥，使用 HTTPS 反向代理，在所选 Expo 项目中打开[推送访问令牌保护](https://docs.expo.dev/push-notifications/sending-notifications/#additional-security)，并按[手机构建说明](../../mobile/README.md#optional-phone-notifications)配置对应平台的 APNs 或 FCM。

通过部署环境的密钥管理功能提供 `RELAY_REGISTRATION_KEY`、`RELAY_EXPO_PROJECT_ID` 和 `RELAY_EXPO_ACCESS_TOKEN`。项目编号与手机构建使用的相同。访问令牌只交给中继，不放到客户端、镜像或日志。只配置部分推送参数时启动会失败。清除后两个变量并重启，即可关闭推送并保留原有连接功能。

推送需要电脑与中继协商到隧道协议 4，协议 3 继续提供原有手机连接。每台手机在「我的 → 通知」逐台选择电脑。选中后，电脑会在配对记录中保存提醒偏好和令牌。撤销配对会一起清除。手机关闭提醒时，可通过原配对的任一可用连接同步，即使当前中继不支持推送。移除电脑或更换配对时，手机会先尝试取得原电脑的停发回执。离线或结果不确定时，保留配对可在重连时重试。若选择仅从本机移除，请在电脑端撤销原配对。

同一提醒只走注册时使用的一条加密中继。电脑需保持在线。免打扰使用手机上次同步的时区偏移，23:00 到次日 08:00 只提醒审批。提醒最多有效 5 分钟。中继会查看 Expo 回执并在收到设备未注册错误时通知在线的原电脑停发。中继收到取消消息后会停止该提醒的排队重试。已在发送中或已交给 Expo 或系统的提醒仍可能在关闭后到达。登记成功、Expo 接收和手机实际收到是三个不同的状态。

## 默认限制

- 同一个 IP 最多同时开 64 个连接，每分钟最多新开 120 个；超了返回 429。可以用环境变量 `RELAY_LIMIT_OPEN`、`RELAY_LIMIT_PER_MINUTE` 改，填 0 表示不限。
- 一台中继最多挂 10,000 台电脑，每台电脑最多同时开 256 个手机连接。
- 手机落后超过 16 MB 时会被断开，重连后从最新画面接着看。

后两项在 `crates/fibo-relay/src/server.rs` 的 `Config` 里，要改就改源码重新构建。还没有按流量计的配额：对所有人开放的中继，先用注册密钥控制谁能挂上来。

## 看每台电脑用了多少流量

中继每小时往日志里写一行，每台这一小时有流量的电脑一行，不记内容：

```
usage machine=3f9a1c0b7d2e from_machine=1834221 to_machine=402117
```

`machine` 是这台电脑令牌哈希的前 12 位，`from_machine` / `to_machine` 是这一小时电脑发出 / 收到的字节，它的手机的流量都算在里面。服务器实际出入的流量约是两者之和的两倍。中继自己不存历史，按天或按月汇总就加日志：

```sh
docker logs fibo-relay 2>/dev/null | awk -F'[ =]' '/^usage /{b[$3]+=$5+$7} END{for(m in b) printf "%s %.1f MB\n", m, b[m]/1e6}'
```

日志会一直涨，`docker run` 时加 `--log-opt max-size=20m --log-opt max-file=10` 让它轮转（每行约 80 字节，挂 100 台电脑时约能存两年多的用量行）。容器删掉重建后，旧日志也跟着没了，要长期留就定期把上面的汇总存下来。

`/healthz` 不说现在挂了几台电脑：谁都能访问它，这个数只该给运行中继的人看。
