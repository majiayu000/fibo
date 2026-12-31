# 只有真实环境才发现的问题

单元测试、假 Agent、网页版和模拟器都过了，放到真手机、真 CLI、真数据上才出问题。这里记下每一条：为什么之前看不到，现在由什么守着。

**要支撑的决定：** 手机功能什么时候才算做完，以及下一轮该先测什么。

**规则：** 改了手机能看到或能操作的东西，要在真手机上走一遍再说做完（做法见下面）。走不了就在汇报里写「没验：真手机」。发现新问题在表里加一行，能写测试的同时写测试。

## 四类问题

| 类型 | 为什么测试看不到 | 下次先查什么 |
|---|---|---|
| **时序和进程寿命** | 测试里所有进程同时启动、用同一份配置 | 换 App、更新插件、断网重连之后，每个长期进程手里的东西还对不对 |
| **平台差异** | 测试和网页版不跑安卓的原生层 | 用了 transform、手势、键盘、权限弹窗的地方 |
| **真 CLI 的行为** | 假 Agent 是我们按自己的理解写的，理解错了测试照样过 | Ctrl-C、Esc、弹框、后台命令在真 CLI 上到底发生什么 |
| **真实的量和时长** | 测试数据少、跑得短 | 几十张卡片、几百 MB 日志、挂一小时的流量和连接数 |

## 记录

| 日期 | 现象 | 类型 | 为什么之前看不到 | 修复 | 现在由什么守着 |
|---|---|---|---|---|---|
| 12-29 | OPPO 上 Claude 提问或出计划后，手机先写「手机无法确认这次按键，请在电脑上处理」，几秒后才出现选项。连量 6 次，最短 3.3 秒 | 时序和进程寿命 | 提问在日志或 hook 里先到，选项要等画面静止 1 秒才读出。审批读好时会再发一次事件，提问和计划没有，手机要等下一次 15 秒心跳才刷新。测试只看卡片内容，没看手机何时得知 | 电脑读好选项就发 `answerable`，已安装的旧手机包也会立刻刷新。推送不认这个事件，不会多响。手机在等待时写「正在读取电脑上的选项…」 | `a_question_that_can_now_be_answered_says_so_once`、`waits.test.ts`。换上修好的电脑端再量 3 次，都在 1.5 秒内。新文案待换手机包后复验 |
| 12-29 | OPPO 上往上翻过对话再发消息，自己那句和回复都落在屏幕外，像没发出去 | 真实的量和时长 | 测试对话短，不到一屏，发送时总在最底部 | 发送或排队后回到最新一条 | 无自动测试。走 `chat.send` 时先往上翻两屏再发，待换手机包后复验 |
| 12-29 | Grok 和 Qoder 第一次进一个目录会先问信不信任，手机上只看到「等你」，没有按钮，只能回电脑答 | 真 CLI 的行为 | 只认得 Claude Code 和 Codex 的信任提示。Grok 没有光标，用 y 和 n 答；Qoder 是编号菜单，窄屏下连选项和页脚都折行 | 两家都出信任卡片。OPPO 实测：Qoder 点「不信任」后退出，Grok 1.0.122 点「信任」后进主界面。Grok 窄屏会把目录从右边截断，这时不出按钮，留给电脑答；分屏太矮、问题滚出屏幕时也不出 | `grok_and_qoder_ask_to_trust_a_folder_too`、`a_folder_grok_cut_is_not_offered_for_trust`，样本是两家的真实画面 |
| 12-29 | 旁屏里的 Codex 审批，手机按钮写「允许，`touch phone-walk- unread.txt` 开头的命令以后不再询问」，文件名中间多一个空格 | 真 CLI 的行为 | Codex 会在单词里的连字符后折行，拼回一行时一律加了空格，按钮写的就不是真正放行的命令 | 连字符后折行直接接上，单独的 `-` 和 `--` 仍留空格 | `only_a_hyphen_inside_a_word_joins_without_a_space`，四份旧样本曾把错的写成期望值，一并改正 |
| 12-29 | OPPO 上，Claude 在后台留了一个网页服务，首页和对话末尾都没写；约了定时唤醒的对话写成「等你验收」 | 真 CLI 的行为 | Claude Code 2.1.358 除了 hook，也开始用 OSC 7501 上报 `done`。电脑收到 `done` 就清掉后台信息，而留下什么只有 Stop hook 列得出。0.1.6 时 Codex 出过同样的问题，当时只补了 Codex | `done` 只结束这一轮，不再清后台信息；等你回答和出错仍然清。换上修好的电脑端后，OPPO 两处都写「后台留着 1 个服务 · 端口 48917」，约了唤醒的写「等后台」 | `done_keeps_what_the_turn_left` |
| 12-29 | 在 Fibo 终端里用 `claude --bg` 开的对话，手机当成还在那个终端里：提问时写「手机无法确认这次按键」；它做完后，从手机发的话敲进了那个终端的 shell 并执行，手机上那句话不见了 | 真 CLI 的行为 | Claude 的后台服务带着启动它的那个终端的环境变量，名下所有对话的 hook 都报成那个终端。12-03 起按 `CLAUDE_CODE_SESSION_KIND=bg` 排除，Claude Code 2.1.358 不再把它传给 hook，排除失效。测试用的是旧变量 | 同时认 `CLAUDE_JOB_DIR`，这个变量只有后台对话的 hook 和命令里有。OPPO 复验：写「它在电脑后台里跑，没有终端」，点「接着聊」运行 `claude attach`，能在手机上回答 | `a_background_session_does_not_name_the_terminal_its_daemon_came_from` |
| 12-29 | 电脑输入框里没发的字带着密钥时，手机的提示把整串密钥显示出来 | 真实的量和时长 | 草稿按屏幕折行读出，密钥折成几行后隐藏规则认不出。测试里的密钥只有一行 | 按折行接回后再找密钥，原来的分段不变。OPPO 复验写「second paragraph [已隐藏] end」 | `a_secret_cut_by_the_edge_of_the_screen_goes_whole` |
| 12-29 | OPPO 首页「已结束」的行看不到怎么结束的，长目录把后面的「终端已关闭」挤没了 | 屏幕 | 整行从尾部截断，说明排在目录后面。示例数据的目录都很短 | 没有分支、只写目录时从中间省略 | 无自动测试，待换手机包后走 `others.groups` 复验 |
| 12-28 | vivo 已能加载会话，仍在 3 分钟内断开 13 次。冷启动连续在线 35 秒，再开选择目录页后又断开 | 时序和进程寿命 | 列表和目录分别读取 Git 信息。目录浏览与搜索会在统计改动的超时开始前，逐个同步打开 Git 文件。主机采样看到多个请求停在同一步 | 一页目录给 Git 识别共留 150 毫秒。已识别的仓库和工作树保留标记，未读完 HEAD 时不显示分支或统计改动。重连不重复读取卡住的路径 | `remote_v2::remote_dirs_browse_and_search_do_not_wait_for_a_blocked_head` |
| 12-28 | 换包后 vivo 收到新提问，点开却报失效。首页一直在同步，约每 12 秒重连一次 | 时序和进程寿命 | 新开的命令行能读完列表。常驻中继里，一次读取 Git HEAD 一直没返回，持有分支缓存锁，后续连接都在等它 | 锁外读取，同一目录共用一次读取，最多同时读 4 个目录。整份列表只等 150 毫秒，及时读到分支名或有未过期缓存时才显示 | `remote_v2_gaps::a_blocked_head_does_not_hold_up_phone_sync` |
| 12-28 | vivo 上的模型名只剩 De、Op、Fa，还多了数字 6，强度也读不到。隔离终端调宽到 95 列，切换已生效却报失败 | 真 CLI 的行为 | Claude Code 2.1.358 在 17 列下分两栏折行，勾选符会盖住名称。强度只显示一档。宽屏回执比名称多了版本号 | 名称被盖住就退出菜单，提示调宽。按实际分栏读出名称和版本，核对本次会话的快捷键和最新回执 | `modes_tests`、`modes_effort_tests`，隔离真 CLI 复查 17、32、39、95 列 |
| 12-28 | vivo 走查时 OpenCode 仍在等读文件，分屏缩到 17 列后审批入口消失。隔离终端重放这帧，普通消息的文字和回车能进入菜单 | 真 CLI 的行为 | 上次最窄的通过样本是 35 列。更窄时文件名和拒绝按钮会被裁掉，连「允许一次」也会换行 | 仅拦截发往残缺菜单的输入。审批仍需调宽后重新核对，旧确认不能复用 | `remote_message_safety` 验证发送和重试都没有写入终端 |
| 12-27 | 在 vivo 打开审批详情时提示已经答过或取消，OpenCode 仍在等原请求。调宽到 95 列后同一文件又能允许 | 真 CLI 的行为 | 电脑分屏只余 39 列，OpenCode 1.19.5 把最右按钮裁成 `Rejec`，快捷键也截断。此前最窄只试了 72 列 | 只在权限标题、三个按钮开头和最后一行的快捷键都对得上，且两行截在同一列时识别。仍从原请求接口核实内容 | `opencode_plugin` 覆盖 35–39 列和相似普通文本。实际分屏及 20 种宽度回放，6 帧漏判降为 0 帧 |
| 12-27 | vivo 前台点开 108 秒前收到的审批却提示失效，OpenCode 仍在等同一次读取 | 时序和进程寿命 | 只测了终端重画完的宽度。从 165 列缩到 82 或 95 列的瞬间，旧行只剩 `ctrl+f` 或 `ctrl+f fullscreen`，后台把它当成新审批 | 只忽略权限按钮后已知快捷键提示的前缀。文件、按钮、其他文字和请求编号变化仍使旧审批失效 | `opencode_plugin` 逐字截断，`only_the_displayed_request_can_receive_one_post` 核对审批标识。50 种宽度的 150 帧回放，修复前 35 帧误判，修复后 0 帧 |
| 12-27 | vivo 锁屏收到三选一后，在电脑按 Esc 撤销，题目消失 111 秒后宿主仍显示等待 | 真 CLI 的行为 | OpenCode 1.19.5 把同一条提问改为错误，随后只有 `tool-calls`，没有整轮中断。插件仅识别权限拒绝 | 只在提问工具明确报告用户取消时把该轮记为中断。普通报错、按键和焦点变化不作取消依据 | `opencode_v2_mirror` 分两次读旧表的同一条提问，`opencode_plugin` 对照权限拒绝与其他错误。未在新插件上复验锁屏 |
| 12-27 | vivo 断网写 A、B、C，恢复后 A 因电脑草稿被扣住。电脑提交自己的草稿后，手机新发 D，Claude 实收 D、A、B、C | 时序和进程寿命 | 之前只测了离线消息之间的顺序，漏了在线发送和「看改动」里的反馈入口 | 同一配对、终端、会话还有未发送消息时，后来的也排队 | `pump-fifo.ts`、`diff-send.test.ts`，真机 `chat.heldsend` |
| 12-27 | 同一次重连后，等待 A 的 B、C 仍标为「重连后发送」 | 时序和进程寿命 | 连上后正好被草稿挡住，队列没有立刻清空 | 在线时标为「等待发送」 | `unsent-line.test.ts` |
| 12-27 | Codex 0.180.0 输入框里有以 `1. ` 开头的半句话，vivo 发一句后两句一起交了。两个空行开头也能复现 | 真 CLI 的行为 | 纯文字把编号当成菜单，把空行当成页脚。Claude 和 Codex 的多段预览也会截断 | 看输入光标、框线和背景，无色终端保留光标前的空行 | `remote_drafts.rs`、`composer.rs`，真机 `chat.heldsend` |
| 12-27 | vivo 上已显示 Claude 的半句话，电脑补写内容后，点旧的「一起发」把手机没显示的内容也交了 | 时序和进程寿命 | 之前从展示到确认，电脑草稿没有变化 | 写入前重核草稿版本。内容变了就显示新预览，原确认不写入 | `an_edit_past_the_preview_holds_text_queue_and_pictures_until_seen`，真机 `chat.heldsend` |
| 12-27 | Claude Code 2.1.358 的「立刻发送」会顺带提交电脑未发的半句话 | 真 CLI 的行为 | 只检查粘贴字节，漏了按键本身也能提交输入框 | 发按键前检查输入框，有草稿就拒绝 | `send_now_must_not_submit_a_draft_alongside_the_queue` |
| 12-27 | OpenCode 1.19.5 首次要求读取文件，电脑能解析权限菜单，vivo 前台却没收到通知 | 真 CLI 的行为 | 82 列下 5 秒内有 62 帧输出，最长停顿 82 毫秒。后台等不到 1 秒静默，状态停在运行中。只在测试会话关动画，同一文件的提示就能送到手机 | 复用每秒一次的终端采样，在权限框首次出现、变化或消失时复核。已经提交的请求仍按原流程核对 | `only_the_displayed_request_can_receive_one_post`，真机走查 `push.allow` 时保留默认动画 |
| 12-27 | vivo 前台审批通知发出 54 秒后点开仍提示失效，OpenCode 还在等同一份文件 | 真 CLI 的行为 | 1.19.5 在 80–83 列、出现右栏的 121–125 列会截短快捷键末尾的 `confirm`。先前回放用的 8 个宽度都避开了这两段 | 只忽略按钮后已知快捷键的截短形式，保留文件、按钮和其他文字的变化 | `opencode_plugin` 对照单栏、带右栏及换行的按键提示。`push.allow` 覆盖两段宽度 |
| 12-26 | Android 16 模拟器停在「通知与设置」，电脑新开第一段对话时 App 退出，提问或审批通知还能送达 | 平台差异 | 首页空列表没有吸顶分组，出现「在跑」后 React Native 才关闭裁剪。此时首页已在后台，原生列表还原子视图失败，报 `addViewAt: index=1 count=0`。已有分组时没复现 | Android 首页从空列表开始就关闭子视图裁剪，保留分组吸顶和列表分批渲染 | `me.settings` 从无分组的首页进入通知页，等第一段会话出现，再检查页面和首页。模拟器原包两次退出，修复后同一进程留在设置页 |
| 12-26 | 亮屏点通知回到 OpenCode 原题，手机只显示「手机无法确认这次按键」，三个选项消失 | 真 CLI 的行为 | OpenCode 1.19.5 在宽屏把项目路径排在选项旁，把版本号排在页脚右下方。识别时把它们当成选项内容和答完后的新输出 | 从末行版本号定位右栏，按显示列读左边的菜单。页脚下真有新输出时仍拒绝作答 | `opencode_plugin` 对照中文选项、右栏、答完后的输出和分页。真 CLI 从 72 到 165 列的 8 种宽度回放，选项一致 |
| 12-26 | vivo 在 Fibo 前台另一段对话中看到新审批横幅，系统通知栏没有新增对应卡片 | 平台差异 | 为了让 Expo 给后台通知加上「允许一次」，Android 服务在 Firebase 分发前去掉了通知标志。Expo 58 的前台处理器直接跳过纯数据消息 | 只在 Firebase 分发期间隐藏标志，交给 Expo 前恢复。保留原消息编号、配对核对和前台确认 | `push.allow` 分开检查前台系统卡片与后台审批按钮。普通通知和真正的纯数据消息保持原样 |
| 12-26 | vivo 锁屏点「允许一次」，解锁后仍停在「通知与设置」，没有进入文件确认页 | 时序和进程寿命 | 原现场在第 173 秒交回 Fibo 时，OpenCode 仍在等同一条读取，电脑已撤下等待。亮屏复测也能重现，改宽后切走焦点，第 23 秒点开就报失效。焦点报告被当成了按键，右栏和快捷键留白也会改变审批标识 | 焦点报告仍交给终端，单发或合并都不算作答。改变宽度保留同一审批，换文件、实际按键或过期仍会失效 | `input_mark_tests`、`managed_session::cli`、`opencode_plugin`，以及 `push.allow` 的路径、取消、确认、重放检查 |
| 12-26 | 电脑重启 Fibo 后，手机点「接着聊」两次都只看到「Agent 已退出」。电脑上 Codex 的 `thread/resume` 报 `serverShuttingDown` | 时序和进程寿命 | 测试会话重连时真实 CLI 还不能恢复，正常启动不会走这条路径 | 已改，待真机复验。Codex 绑定会话后仍可能恢复失败。仅在确认是本次恢复、末行报告服务关闭时显示具体原因，不传终端原文 | `remote_others.rs`、`chatTarget.test.ts`。走 `chat.ended.resume` 时核对本次启动和换会话后的提示 |
| 12-26 | Codex 计划模式下的三选一题，题干以「2)」开头。手机「看终端」能读到三项说明，选项按钮只有名称 | 真 CLI 的行为 | 实际电脑发来的卡片没有 `choice_notes`，直接传入带说明的测试卡片看不到 | 已改，待真机复验。日志题干的 `2)` 在菜单中会显示为 `2.`。去掉日志附带的标题和选项后，核对完整题干和每个选项，换题不沿用说明 | `snapshot.rs` 的手机卡片测试，`card.notes` 与「看终端」逐项核对 |
| 12-26 | 真机第一次打开 Codex 只读会话的「换权限」，两次查看都只有标题。关掉再打开，四项权限和说明正常显示 | 真 CLI 的行为 | 只用已填好的权限列表测不到首次读取过程 | 已改，待真机复验。隔离终端先画标题和按键提示时，后台会成功返回空列表。现在在同一次打开中等候选项，超时则报错 | `remote_modes.rs` 覆盖延迟和始终为空。走 `chat.sheet` 时首次打开和重开各看一次 |
| 12-26 | vivo 上点开测试仓库中的 PNG，放大后先竖向再横向拖动，再点缩小，预览区变成空白。两次均复现，返回对话重新打开可见 | 平台差异 | 只打开图片或只放大，看不到拖动后缩小的结果 | 已改，待真机复验。缩回适合窗口的尺寸时移除横竖两个滚动容器，避免沿用大图位置 | `picture-zoom.ts` 检查缩放前后的组件。走 `chat.filemedia` 时沿两个方向拖动再缩小，核对整张图 |
| 12-26 | 真机走查时，系统横幅出现在对话截图里，下一次操作才被前台检查拦下 | 平台差异 | 截图前确认 Fibo 在前台，仍可能在截取时遇到系统浮层 | 已停下走查并删除受影响的截图、预览和界面记录。脚本未改 | 无自动测试，逐张检查走查截图 |
| 12-25 | App 开着时改系统字体大小，回来点首页任意一行就崩（模拟器安卓 16，2 次都复现）：`The imperative router is unavailable before the first render has finished`。深色切换不崩，重开 App 恢复 | 平台差异 | 清单文件的 `configChanges` 没有 `fontScale`，系统会重建页面。新页面先绑好导航，旧页面卸载时又把它清空（expo-router 58.0.30 `routingQueueContext.js` 的清理函数）。网页版和测试只有一个页面，不会重建 | expo-router 升到 58.0.34：谁后打开谁管导航，旧页面卸载不再清掉新页面的 | `router-relaunch.test.ts` 按安卓的顺序装卸两个页面；换旧版即报同一句话 |
| 12-25 | 电脑上把会话标成「做完了」，手机上开着的对话要过 6–12 秒才变，右上角的「完成」这段时间还在；电脑上重开则 2 秒内就变 | 时序和进程寿命 | 后台只在会话变成等你验收时发事件，标完成不发，手机等 15 秒一次的定时刷新。测试直接给新卡片，看不到这段等待 | 没修，只记下 | 无 |
| 12-25 | 对话页没有输入框时，最下面一块贴着系统手势条：「只看」权限那行字被压住，信任文件夹、终端已关闭的卡片下边框和它重叠（模拟器安卓 16，手势导航） | 平台差异 | 网页版没有手势条；平时最下面是输入框，它自己留了空 | 没修，只记下 | 无 |
| 12-24 | 手机上新开 Codex 会话，停在「Hooks need review」（插件更新后有 hook 没审），手机只写「尚未识别对话，暂时不能发送，有问题请在电脑上处理」，看不出在等什么，也答不了 | 真 CLI 的行为 | 这一屏只在 hook 变过之后出现，测试机上的 hook 都审过。Codex 0.179.0 每开一个新会话都会停一次，直到在电脑上审完 | 读出这一屏，手机给一张卡：有几个 hook 要审、hook 是什么，按钮只有「先不用，继续」（只按一次 Esc，那些 hook 不运行）。信任要在电脑上看过再定，手机上不给。审查页里按 `t` 就是全部信任，所以这两屏开着时发消息、`fibo key` 都拦住 | `remote_update.rs`、`screen_ask/first.rs`、`approval.ts`；`new.task` 碰到这一屏时按它走一次 |
| 12-24 | 「我的」里点「外观」，打开的是设置页顶部，外观在第三段，要自己往下滚 | 真机走查 | 网页预览的窗口高，一屏能看到外观那一段 | 「外观」带着位置打开设置页，直接滚到「外观与安全」 | 无自动测试，走 `me.settings` 时点一次「外观」 |
| 12-21 | 发出补充消息后不能再回答原题 | 真 CLI 的行为 | Codex 0.179.0 收到普通消息后撤下待答题，Shift+左也打不开。单题和双题在独立终端里都能复现 | 收起时告诉用户直接发消息可能结束提问，给出展开答题的入口 | `card.question` 分轮验证补充和答题，核对终端收到的消息类型 |
| 12-21 | 长对话把「展开问题」和选项挤到输入框后面 | 真实的量和时长 | 模拟器只放了两行聊天，真机已有多轮长回复。历史列表和题面同时按内容高度收缩 | 历史列表只拿题面和输入框用完后的剩余高度，题面过长仍可滚动 | `card.question` 在长历史下分别检查收起、展开和键盘弹起 |
| 12-20 | vivo 锁屏收到 OpenCode 审批，通知中未见「允许一次」 | 真机和真 CLI | 0.1.9（8）收到已认证的 OpenCode 1.19.5 单文件读取审批，展开通知也没有按钮。Android 16 模拟器复现时，FCM 在后台直接展示通知，Expo 没有机会添加类别操作 | Android 将带 `fiboApproval` 和消息正文的推送交给 Expo 展示，沿用原来的前台确认。其他通知照旧 | `push.allow` 在 vivo Android 16 的 0.1.10（9）复验。锁定时系统收到 1 个「允许一次」，解锁后展开新通知可见按钮。取消后仍待批，另一次确认只读取 1 次，复点无效。模拟器也验证了锁屏点击、解锁、前台确认 |
| 12-20 | vivo 上 Fibo 的整张通知在锁屏消失 | 平台差异 | 系统总开关已开，Fibo 的应用通知设置仍为 `isShowKeyguard=false`。按通知 ID 核对，提问和带「允许一次」的审批均已送达，vivo 对两条通知都记录了 `keyguard notification switch close` | 在应用通知设置中开启 Fibo 的「锁屏通知」，详情仍跟随系统 | `push.wait` 和 `push.allow` 分开核对送达、锁屏可见性和前台确认。12-21 退出设置后复读 `isShowKeyguard=true`，按机主要求保持亮屏，未再锁屏核对实显 |
| 12-20 | Codex 等待确认计划，手机只显示「等你验收」 | 真机和真 CLI | Codex 0.179.0 写完计划后上报 `done`。终端仍在问 `Implement this plan?`，`fibo explain` 命中 `implement_plan`，后台却把等待覆盖成了已完成。宽屏、窄屏都能复现 | 该菜单仍在时，手机和桌面都保留等待。手机按原文显示执行、清空上下文后执行、继续计划三项，菜单消失后恢复正常判定 | `codex_plan_survives_done_until_the_menu_closes` 验证两种到达顺序、选项、旧按钮失效和错误优先。真机 `card.plan` 对照终端选择和手机卡片 |
| 12-20 | 50 列下 Codex 单选有题目却只能回电脑处理 | 真机和真 CLI | Codex 0.179.0 把取消快捷键挪到下一行，去掉分隔符。倒计时出现后标题行占满，容易和题干连起来。Cursor 的本地菜单回放也出现按键提示在单词中间折行 | 按顺序核对全部快捷键，分开倒计时与题目。Cursor 导航只认逐字完整的页脚 | `codex_notes_and_the_free_text_row_are_not_answers` 复用现场抓到的终端输出，`arrow_menus_are_navigated_without_digit_shortcuts` |
| 12-20 | Pi 选择框已经显示，Fibo 仍判断为空闲 | 真 CLI 的行为 | 手写的样例把按键提示当成最后一行。Pi 1.10.0 的原生选择框把目录和用量画在下面，取消键也显示为 escape/ctrl+c | 按实际提示、边框和用量行识别正在显示的选择框 | `arrow_menus_are_navigated_without_digit_shortcuts`，离线原生选择框下移、回车返回 Beta，提交后不再提供按钮 |
| 12-19 | Gemini 和 Kimi 都有会话记录，手机却收不到正在等人的菜单 | 真 CLI 的行为 | 检查启动命令和回放终端画面时已经指定了 Agent。让独立后台自己识别，Gemini 0.74.1 用 Node 执行 bin 链接，Kimi 2.10.1 把进程名改成了 kimi-code | 识别实际入口和运行时名称，仍要核实当前会话 | `installed_node_and_bun_entrypoints_keep_their_agent_identity`，真实 CLI 单选和命令审批复测 |
| 12-19 | Kimi 的问题按 2 后停在复核页，尚未提交 | 真 CLI 的行为 | 单题也要第二次确认，单看选项页容易误判 | 问题页、复核页都只提示，命令审批仍能单独确认 | `the_phone_offers_only_single_key_answers_for_each_active_menu` |
| 12-19 | 长按删除待发消息后，第一次点详情、看终端或允许没有反应 | 真机交互 | 原来的测试直接调用长按回调，测不到手指抬起之前控件已消失。vivo 上同一审批、同一坐标，删除前点一次能打开，删除后要两次 | 立即从待发队列删除，当前对话仍显示原列表直到松手 | `mobile/test/unsent-line.test.ts` 核对删除顺序；真机 `card.sendguard` 在删除前后分别点一次详情 |
| 12-19 | 手机加号显示逐个确认，打开权限却勾着只读 | 真 CLI | 同一会话的 `turn_context` 是 `on-request` 加 `read-only`。摘要只看了审批策略，忽略了只读沙箱 | 这组条件按真菜单显示只读。旧日志重读，仍可逐次请求单个命令，不更改权限 | `remote_v2_gaps::model_and_permission_come_from_each_clis_log`，真机 `chat.sheet` 对照摘要和已选行 |
| 12-19 | 25 列下 Codex 模型和档位菜单已打开，手机却报打不开 | 真 CLI | 模型、档位、权限标题换行，当前模型的标记另起一行。长目录把切换结果推到倒数第四行 | 按菜单原词拼接相邻的标题和当前标记，从输入框下方读取实际档位 | `codex_wraps_titles_current_and_the_footer_at_25_columns`、`remote_modes` |
| 12-19 | 收起的追问短暂变回在跑，展开键消失 | 真 CLI | Codex 等待期间出现 `? 1 question · 9s`，之前采集的是没有秒数的同一个菜单 | 同时核对标题、题数、快捷键和输入框，只忽略变化的秒数，保留本题的按键标识 | `host/wait.rs` 对照有无秒数时的标识，`remote_message_safety` 在带秒数的画面上展开 |
| 12-19 | Codex 0.179.0 展开三选一，手机仍显示在跑，点第二项无效 | 真 CLI | 提问后还有 `exec` 和分开记录的 `clock.sleep`。计时行不停刷新，读屏等不到静止，程序还报 working | 保留待答状态。运行时也检查收起和展开的菜单，按题干和选项核对原文，收起时只提供展开 | `async_question_tests`、`host/wait.rs` 的折行、缺题和缺号测试，真机 `card.question` |
| 12-19 | Codex 把聊天消息当成三选一的答案，断网补发也会交卷 | 真 CLI | 新版页脚写着 `enter submit`，旧的菜单规则没认到 | 连续发送和补发都先停住。写入前再看一次画面，换题后拒绝旧按键，只发所选数字 | `remote_message_safety::codex_follow_up_opens_then_accepts_only_a_choice_for_the_current_question`、`mobile/test/waits.test.ts` |
| 12-19 | 新目录首条命令停在审批，手机显示未关联对话 | 时序和进程寿命 | 用 `fibo split -- codex …` 直接带任务时，窄屏审批会在首次读屏前盖住整段任务，后台又没有拿到启动任务 | 将直接启动的 Codex 任务交给已有的唯一匹配逻辑。用折行问句识别审批。命令被折成行数时不提供允许键 | `managed_session/cli_launch_race.rs`、`approval-narrow-0179.txt`、`a_codex_approval_with_the_command_folded_cannot_send_yes` |
| 12-19 | Codex 档位可列出，切到 High 却报没有只改本次会话的选项 | 真 CLI | 0.179.0 提示 `enter session · esc back`，原来用 `s session` | 模型和档位都只按菜单明示的会话键 | `remote_modes::codex_179_uses_the_advertised_session_key_for_effort_and_model` |
| 12-19 | 电脑等着信任目录，手机没有卡片也没有处理提示 | 真 CLI | Codex 新增退出快捷键，Claude 2.1.352 的确认提示改了大小写。目录名还可能折行 | 按两种真机页脚识别目录和选项，无法确认的首次提示引导去电脑处理 | `agents/trust.rs`、`mobile/test/waits.test.ts` 和真机 `handoff` |
| 12-19 | Claude Code 本地命令还在跑，手机点立刻发送却说这一轮已结束 | 真 CLI | 本地命令已经在屏幕上运行，日志还没有新轮次，按键校验与手机看到的状态不同 | 发送前和按键写入时都按同一份可见状态判断，检查会话、轮次和当前菜单 | `remote_v2_agents::claude_local_queue_uses_the_working_phase_shown_on_the_phone` |
| 12-19 | 手机露出 Claude Code 本地命令的 bash 标签 | 真 CLI | 本地命令会把标准输出和错误流装在一条用户记录里 | 只拆开本地记录中成对的标签，保留两路输出、普通消息和未写完的记录 | `remote_v2_agents::claude_local_shell_messages_preserve_the_command_and_both_streams` |
| 12-19 | 语音输入把“请只回复”听成“请知回复” | 真机音频 | 相同采样率的本地音频也能复现，原转写提示主要是编程词 | 给普通话转写补充常用口述句。保留模型原文，同音字仍可能听错 | `chat.voice`。两种合成声音共 63 条，忽略标点和大小写，整句正确从 32 条增至 43 条 |
| 12-19 | 走查脚本丢失测试终端，点照片又报有两个同名入口 | 平台差异 | 成功启动返回 `id`。安卓把一张卡片和它内部的同名文字各报了一次 | 取实际终端字段，只合并同名且位置包含的节点 | `scripts/test_phone_walk.py` 的启动和同名按钮测试 |
| 12-10 | v0.1.6 走查 `card.plan`：Claude 2.1.340 的计划确认屏成了审批卡片，全文页写「它要运行」，按「允许」就是在 1 号「Yes, and use auto mode」上回车，会话切到 auto mode | 真 CLI、版本 | 2.1.340 把「Claude has written up a plan…」换成标题 Ready to code? 和与审批同一句的「Would you like to proceed?」；`plan` 规则只认旧句子，`approval` 规则排在前面先拿走了；测试里只有旧版的计划屏 | `plan` 规则改挂 3 号「Tell Claude what to change」并排到审批前面，新旧两种屏都认；1 号是 auto mode 的计划屏发 `wait_kind: plan`，手机给「开始（改动逐个问我）」按 2、「开始并切 auto」按 1、「改计划…」走 3 号加一段话；旧手机收到 `plan` 仍是 ↑ ↓ 回车 | `screen_fixtures.rs` 的 `claude/plan-ready-to-code-real.txt`，`screen_plan.rs` 两条单测，`mobile/test/waits.test.ts` 计划那条；真机待合并后复验 `card.plan` |
| 12-10 | 换上 #796 后真机走 `card.plan`：计划被认成计划了，但始终没有「它要按这个计划开始」和两个开始按钮，只有 ↑ ↓ 回车 | 真数据、配置 | 这台电脑的 Claude 默认放行，计划屏 1 号是「Yes, and switch to BYPASS PERMISSIONS」而不是 auto mode；#796 有意只在 1 号是 auto 时给按钮，测试样本里 1 号都是 auto | 本分支：放行模式下 1 号是 bypass permissions 且 2 号逐个确认、3 号改计划时发 `wait_kind: plan_manual`，手机隐藏危险的 1 号按钮，保留「开始（改动逐个问我）」（发 2）和「改计划…」（发 3 + 输入）；旧手机不认 `plan_manual`，仍安全降级 ↑ ↓ 回车 | `screen_plan::tests::bypass_plan_keeps_only_manual_start_and_change_plan`、`fibo-core::remote_cards::tests::wait_kind_classifies_canonical_waits_independently_of_locale`、`mobile/test/waits.test.ts`；真机待复验 `card.plan` |
| 12-10 | 语音按住说话：输入框里没发的草稿被直接拼在语音那句前面一起发出（「phone-walk draft keep me帮我把首页…」） | 真机、交互 | 语音只能在真机上按住说话；单测里输入框是空的 | 本分支：按住说话完成转写直接发送只发语音文本，不再拼接或清空输入框原有草稿和图片；发送失败时把语音文本放进保留草稿（空框时回填） | `mobile/test/voice-send.test.ts`；真机待复验 `chat.voice` 先写一句草稿再按住说话 |
| 11-28 | 已关终端的对话（日志已删）停在对话页，底部那行在「正在读更早的消息…」和「这份日志已经不在了…点这里再试一次」之间不停切换，用户看着一闪一闪 | 时序和进程寿命 | 只有一条消息的列表永远在顶部，读失败后提示变高、列表高度变，`onEndReached` 再触发一次重读；网页和测试里没有日志被删的已关终端 | 读更早的消息失败后不再自动重读，点「再试一次」才读 | 没有自动测试；旧包连拍 30 张抓到两次切换（本地 `scratchpad`）。新包上那段对话已不再进入可读回的状态，修复没在原场景复验 |
| 11-27 | Android 0.1.4 连桌面 1759，前台 `ping` 被手机打断后，Claude 在 14:43:42 已记中断，Fibo 在 14:43:49 仍向手机返回「它没有停」。下一轮直到 14:44:44 才开始 | 真 CLI、时序 | 旧的标题或屏幕忙碌信号能盖过新的结束记录。测试注入残留信号，原来会把已中断的回合判成「在跑」 | 忽略结束前残留的忙碌信号。结束后新出现的信号即使在同一秒，也可显示下一轮。超时文案改为暂时未确认 | `an_ended_turn_outlasts_its_old_busy_cues`；候选待真机复验。原始截图 `2026-11-27-phone-walk-3/chat.stop-3.png` |
| 11-11 | Claude 2.1.322 首次 ExitPlanMode 已在电脑显示两步计划和确认选项，手机却只显示「CLI 请求工具审批（Hook）」，没有计划正文；取消并重新调用后出现计划正文。可点「看终端」走退路 | 真 CLI、版本 | 11-08 有过同样表象的修复记录；本轮真 CLI 首次审批再次复现，不能只用带 plan 字段的模拟输入或重试成功证明当前 CLI 可用。本次原始日志确认首次 Write 与 ExitPlanMode 并行，后者参数为空 | 本分支：从 CLI 日志自己的 slug 定位计划文件；Write 结果和审批 Hook 刷新正文，批准结果没有退出码也能离开等待。空参数、文件稍后落盘及重启有回归测试；新宿主真机已验并行 Write 后显示最新正文及箭头回车批准 | 本地私有证据 `<本机证据目录>/mooring/2026-11-11-phone-walk-2/card.plan-1.png`、`card.plan-2.png`、`chat.terminal-3.png`、`plan-before.txt` 与 `keys-*.txt` |
| 11-10 | 跑着时发的排队消息插进来后，那一轮的回复没有「干了 N 秒 · 跑了 1 个命令」，ping 那次调用在对话里看不到（11-09 已见） | 真 CLI | 真 Claude 在一轮中途把排队消息记成用户消息，夹在调用和回复之间；测试里的轮次都是「你说 → 调用 → 回复」 | #281：一段工作从 Agent 的上一条消息算起，不再从任何人的上一条算起；看它做了什么的列表同样改 | `log_index/chat/queued_tests.rs`；撤回后 (50, 0, 0)；11-12 真机走过 |
| 11-10 | 计划卡片里是原始 markdown，`#`、`##` 原样显示（11-09 已见） | 真 CLI | 测试里的计划只有一行标题和编号步骤，没看手机上怎么显示 | #281：电脑端拿掉标题的 `#` 和加粗的 `**` | `content/tests/turn_tests.rs` 计划那段；撤回后失败；11-12 真机走过 |
| 11-10 | 断网时从深链重开对话，页面是「这段对话还没有消息」，输入框下写「尚未识别对话，暂时不能发送」；写的话留在输入框里，不进「重连后发送」。停在对话里再断网就正常排队 | 时序和进程寿命 | 清单的断网项一直是先进对话再断网；对话内容要连上电脑才拿得到，断网时新开的页面认不出是哪段对话 | #281：没连上时用卡片记着的对话 id 排进「重连后发送」，空页写「电脑没连上，连上后这里显示这段对话」。断网时旧消息仍看不到，要连上才读得到 | `mobile/test/sent.test.ts`「written while the computer is away, a message still knows its conversation」；11-12 真机走过 |
| 11-10 | 从手机发图，发出后自己的气泡里没有缩略图，只在文字末尾多一段「[Image #1]」 | 真 CLI | 真 Claude 把图片写成记录里的 `[Image #N]` 占位，手机照原文显示；假 Agent 不产生这个占位 | #281：气泡把标记换成开头的「[1 张图片]」，和发送中那条一致。缩略图仍没有：记录里只有占位，图在电脑上 | `mobile/test/sent.test.ts`「a logged message shows its pictures the way it read while sending」；11-12 真机走过 |
| 11-12 | 按「停下」或拒绝审批后，那一轮没有回复，它的调用和时长并进了下一条回复：diff-ready 那条写「干了 2 分钟 · 跑了 1 个命令」，实际约 20 秒、没跑命令，那 1 个命令是被停下的 ping（拒绝后同样：BLUE-REASON 那条算上了被拒的 touch） | 真 CLI | 真 Claude 中断时只记一行「[Request interrupted by user…]」，没有回复；#281 让一段工作从 Agent 的上一条消息算起，测试里中断之后没有下一轮。#281 之前这些调用哪条回复都不算 | #317：一段工作从 Agent 的上一条消息或之后最近一次中断算起，按页计数遇到中断清空；中断记录本来就在索引里，旧对话不用重建。被停下那轮的调用不再出现在任何回复的计数里 | `log_index/chat/queued_tests.rs`「a_stopped_turn_does_not_count_on_the_next_reply」，撤回后 (1, 120)；11-12 17:10 真机走过：停下后 diff-ready 那条「干了 14 秒 · 改了 notes.txt」，列表只有 Write、Edit；拒绝后 BLUE-REASON 那条不带被拒的命令 |
| 11-12 | 计划卡片里行内代码的反引号原样显示（`` `epsilon` ``） | 真 CLI | #281 只拿掉了标题的 `#` 和加粗的 `**`，测试里的计划没有行内代码 | #329：每行去掉成对的单个反引号，整行的 ``` 围栏不动；真机还没看过（电脑 App 是 #329 之前的 0acc31b） | `content/tests/turn_tests.rs` 计划那段；真机截图 `2026-11-12-phone-walk-3/card.plan-1.png` |
| 11-13 | 新任务带图片（#320）：Claude Code 那条气泡写「[1 张图片] …」，Codex 那条只有文字，没有「[1 张图片]」 | 真 CLI | Codex 把图记在消息外，日志里的用户消息只有文字；Claude 的 `@路径` 在消息里，手机能折成「[N 张图片]」。两边都读到了图（都答 WALK 4217） | 没修，只记下 | 无；真机截图 `2026-11-13-phone-walk/new.task-7.png`、`new.task-10.png` |
| 11-16 | 断网时排着的消息，重连后撞上打开的审批被挡，标成「没发出去（点一下重发）」；审批答完再点，永远还是「它在等你审批」，只能删掉重打 | 真数据 | 手机重发沿用原请求编号，后台 `once` 把第一次的拒绝记成这个编号的最终结果；原来的测试每次发送都是新请求，没有「同一编号再来一次」 | `db9130b0`（随 #366 合入）：写入前被挡的拒绝不留结果，同一编号重发重新执行。修复前已被挡的那条仍要删掉重打（结果留一天） | `remote_message_safety::approval_blocks_text_images_queue_steer_and_sendnow` 里同编号重发那段；真机截图 `2026-11-16-phone-walk-2/card.sendguard-*.png` |
| 11-16 | 两处会告诉你下一步怎么做的提示被省略号截掉：首页另一台电脑那行「…协议不一致，请把两端更新到同一版本」，对话里「没发出去：…（点一下重发，按住删除）」 | 真数据 | 原因文字比测试里的短句长，一行放不下；网页版窗口宽 | 没修，只记下 | 无；真机截图 `2026-11-16-phone-walk-2/home.list-1.png`、`card.sendguard-5.png` |
| 11-09 | 「在跑」区块切到终端，最后 8 行全是 Claude 的输入框、Tip 和底栏，看不到它在做什么 | 真 CLI | 测试里的屏幕是自己造的几行字，没有真 Claude 那样常驻在底部的输入框和状态栏 | #262：去掉最后两条横线之间的输入框和它下面的部分再取 | `mobile/test/tools.test.ts`「leaves out the input box and the footer under it」；11-09 OPPO PMA110 上重测看到 Bash(ping) Running… |
| 11-09 | 「终端最后几行」里 Claude 的 `⏵⏵` 显示成方框，`⏺` 变成橙色图标 | 平台 | 安卓系统字体没有 `⏵`，`⏺` 被当成 emoji 画；电脑和网页的等宽字体都有这两个字。第一次全量走查时看到的 | 代码已修（`36992dba`：换成手机字体有的 `▸` `●`），真机待复验 | 无自动测试；11-09 OPPO PMA110 全量走查 `chat.terminal` 的截图 |
| 11-09 | 记录被改短后，手机按 #186 整份换掉对话，但改写前那一轮的「干了 7 秒 · 跑了 1 个命令」没了；后台给的命令数从 1 变成 0 | 量 | 测试日志都小于 128 KiB。后台发现文件变短后只重读最后 128 KiB（和首次建索引一样），更早的工具调用要等「读回」；这次 491 KB 的记录里 echo 在第 286,783 字节。先清空再写的截法是从空文件一路追加读全的，看不出来 | 未修。真 Claude 不截短自己的记录；会改写历史的 CLI 上，改写前的回合摘要可能少算，翻到顶读回后才对 | 无自动测试；11-09 OPPO PMA110 上用 `os.truncate` 截短测试会话复现，`toolcalls` 返回 `calls: []` |
| 11-08 | 键盘挡住「新任务」的开始键、「记一件待办」的记下键和底部弹出的输入框（要求修改、新建文件夹）；聊天页输入框和键盘之间多空一截 | 平台 | RN 0.88 安卓全屏绘制，窗口不再为键盘缩小；只有聊天页包了 `KeyboardAvoidingView`，弹框只在 iOS 生效。网页版和 iOS 看不到。用户在真手机（搜狗输入法）上报的 | 所有带输入框的页面统一包 `KeyboardSafe`（`mobile/src/ui/keyboard.tsx`），键盘弹起时不再留系统栏的空 | 无自动测试，靠真机看：11-08 OPPO PMA110（安卓 16）＋搜狗九宫格，旧包在「新任务」复现（开始键整个不见），新包修好；同一台上旧包的聊天页没被挡，搜狗拼音候选出来也没挡 |
| 11-08 | Claude 用提问框问三选一，手机只写「等你回答」，点进去只有「CLI 请求工具审批（Hook）」和 Esc，会话卡住 | 真 CLI | 这一版 Claude Code 答完才把 AskUserQuestion 写进日志，答之前只有 PermissionRequest hook；测试里的提问都从日志读 | `b7b9b93`：读 hook 的 tool_input，给手机编号选项 | `turn_tests::a_question_asked_through_the_permission_hook_keeps_its_question_and_choices` |
| 11-08 | Claude 计划模式问「按这个计划开始做吗」，手机只显示「CLI 请求工具审批（Hook）」；计划里的「1. 2.」步骤还会被手机当成选项按钮 | 真 CLI | ExitPlanMode 也走 PermissionRequest，没人读它的 tool_input；菜单文字随版本和模式变 | 读出计划进卡片，步骤号改成「1、」，不给按钮，手机用看终端加 ↑ ↓ 回车（真 Claude 2.1.319 从手机批准成功） | `turn_tests::a_question_asked_through_the_permission_hook_keeps_its_question_and_choices` |
| 11-08 | 多选题按数字只是勾选，还要移到 Submit、再确认一次「Submit answers」 | 真 CLI | 只按单选题设计过数字键 | 多题或多选不给按钮，手机用 ↑ ↓ 回车（真 Claude 上从手机走完整个多选） | `content::tests::a_question_tool_offers_buttons_only_for_one_single_choice_question` |
| 11-08 | Codex 启动先弹「Update available」菜单，此时还没有对话，手机上只是一个 shell，没有路走 | 真 CLI | 菜单不写日志、不发 hook，测试里的 Codex 没有更新可用 | Agent 起来但还没对话时，对话页给看终端和 ↑ ↓ 回车 Esc（真 Codex 0.166 从手机选了 Skip） | 无自动测试，靠真机看 |
| 11-08 | Claude 用提问框问三选一，手机只写「等你回答」，点进去只有「CLI 请求工具审批（Hook）」和 Esc，会话卡住 | 真 CLI | 这一版 Claude Code 答完才把 AskUserQuestion 写进日志，答之前只有 PermissionRequest hook；测试里的提问都从日志读 | `b7b9b93`：读 hook 的 tool_input，给手机编号选项（真 Claude 2.1.319 上从手机点「蓝色」，数字键直接答上） | `turn_tests::a_question_asked_through_the_permission_hook_keeps_its_question_and_choices` |
| 11-07 | OpenCode 有时不认：权限框弹着，手机没有卡片。提示词短能认，长到折行就认不出，看着随机 | 时序 | 换 App 不更新插件，机器上还是 0.2.1，提示词时间全是 0，「按回车的时间」这条证据失效，只剩屏幕原文，而 `┃` 把折行的提示词隔开。仓库和测试都是 0.2.2 | 更新插件到 0.2.2 后同样的长提示词能认；`mooring plugins` 看是否「可更新」。换 App 后不自动更新插件这点没改 | 无自动测试，靠真机看 |
| 11-07 | `mooring run opencode` 必定超时「一直没有出现输入框」，任务没交 | 真 CLI | 就绪判断只认 `❯ › >`，OpenCode 的框没有箭头；插件测试没走 `run` | 插件声明 `input_hint` | `tests/opencode_plugin.rs` 的 `its_empty_input_box_counts_as_ready_and_its_output_does_not` |
| 11-07 | 手机点「允许」多弹一个框，写「电脑没读出它要做什么」，其实读出来了 | 时序 | 手机连的 `mooring remote` 比插件更新早启动 7 秒，还记着旧插件。协议测试每次都起新进程，碰不到 | #165：只看卡片上的字段，不查本进程的注册表 | `remote::asks::api_tests::an_approval_from_the_api_is_read_off_the_card` |
| 11-07 | OpenCode 被中断或拒绝权限后一直「在跑」；Mooring 的中断发 Ctrl-C，会把它整个退出 | 真 CLI | 只读日志时看不到；中断和拒绝不写 `step-finish`，Ctrl-C 的后果要真按才知道 | #134：插件声明中断按键，SQL 补报错和中断 | `tests/opencode_plugin.rs` |
| 11-07 | 开了本地端口后，跨站请求能在 OpenCode 里建会话 | 真 CLI | 接口本身是好的，这是把它打开后才有的风险，要真发一个跨站请求才看得到 | #148：每次启动随机密码，无密码 401 | `cli_http::tests::credentials_go_in_the_header`（只守请求头；401 是当时实测的） |
| 11-06 | 正在跑后台脚本的 Claude，换 App 后变「等后台」 | 时序 | 宽限期 2 分钟内都对；要等够时间、而且不再有 hook 才会错 | `12f4ce8`：启动时按进程号找回 | `restart_binding::a_new_host_finds_the_process_of_a_quiet_plain_claude` |
| 11-06 | 收件箱「11 件等你」要翻两屏才找到；每行开头都是「全部放行」，等于没说 | 量 | 演示数据只有几张卡片，全部放行也不是常态 | `4459fca` | `mobile/test/inbox.test.ts`、`modes.test.ts` |
| 11-06 | 手机挂着每小时 54–76 MB 流量 | 量 | 只有真挂着、按 uid 读流量才看得到；一份列表被拆成几十条消息，每条事件又整份重发 | `70412e9`：只发变化的卡片。真机 0.7 MB/时（当时的事件率） | 进度页记的真机读数 |
| 11-06 | 279 MB 的日志，手机上只看到 2 条消息 | 量 | 测试日志很小；第一次只读尾部 128 KiB | `892fd4a`：翻到头时读回 | 见 `v2-plan.md` |
| 11-05 | 安卓上「这个对话没有消息」左右镜像 | 平台 | 倒序列表的翻转样式在安卓是上下左右都翻，iOS 和网页只翻上下 | `9ddcadf` | 无自动测试，靠真机看 |
| 11-05 | 同一部手机最多同时 20 条连接 | 时序 | 显示看着正常，翻 `remote-log.jsonl` 才看到成批连接；拨号途中再连会多拨 | `ef31787` | 见提交说明 |
| 11-05 | 审批卡片写错命令：真 Claude Code 的 Tip 行顶替了命令；`git push` 的二次确认也丢了 | 真 CLI | 假 Agent 画的画面里没有 Tip 行 | `94ed0cc`：解析挪到电脑上，加 `ask` | 见 `v2-plan.md`「真机实测查出的问题」 |
| 11-05 | 手机「停下」对 Codex 没真停；Codex 空闲时收到 Ctrl-C 会退出 | 真 CLI | 只有真 Codex 才这样，Esc 后命令还接着跑 | `38e4c5c` | `v2-plan.md` 的真实 CLI 行为表 |
| 11-20 | build 1479 的 Codex 会话里，手机声称排队消息已立刻发出。Codex 在上一轮结束后才读到它 | 真 CLI | Codex 的回车可以发送新文字，空输入框时按回车不会把队列送进当前步骤。宿主把两个能力报成了一个 | 分开声明两项能力，旧客户端的空输入立刻发送请求也会被拒绝 | build 1537，Android 真机两条 Codex 消息确实按顺序排队，气泡没有立刻发送入口。证据 `2026-11-20-phone-walk-4/chat.sendnow-1.png` |
| 12-30 | 复查上面的中断提示，vivo 在窄旁屏里停下 Codex 后只显示「停下了」，同一终端的测试命令还在运行 | 真 CLI 的行为 | 旧用例里的页脚保留了 `/stop to close`。这次 Codex 只画到 `1 background terminal running · /ps to view · /s`，额度警告和折行标题又把它推到了倒数第七行。即使中断回执报了警，后续列表也只保留正常结束回合的后台信息 | 同一行的运行提示和 `/ps to view` 也能确认后台仍有命令。中断后保留屏幕上的进程提示，仍显示「停下了」，不替用户关服务 | `a_narrow_side_pane_cuts_off_the_close_shortcut`、`a_wrapped_title_and_quota_warning_move_the_footer_up`、`remote_stop_reports_a_command_still_running_after_codex_logs_the_interrupt` |
| 12-30 | vivo 上中断 Codex 时，终端突然建议换模型，测试进程仍在，手机却没有提示 | 真 CLI 的行为 | 额度降到 10% 以下时，换模型菜单能盖住整个页脚。收起菜单后才看见后台进程 | 只在确实显示换模型菜单时提示无法确认，不选模型也不猜后台有几个进程。菜单退出后再按页脚同步状态 | `remote_stop_cannot_verify_commands_behind_the_codex_rate_limit_menu`、`a_quota_warning_alone_does_not_hide_the_interrupt_result` |
| 11-20 | build 1537 的 Codex 忙时，空输入框仍写「现在发的会马上插进这一步」，按发送实际将两条消息排队，ping 结束后才按顺序进入对话 | 真 CLI、输入方式 | 输入框使用宿主报出的普通回车行为，Composer 在这个测试里实际选择了 queue；气泡已正确写「已排队」 | 输入框按 Composer 将实际发送的模式选提示。只有未指定排队或引导时，才用宿主报的普通回车行为 | Android 真机 `2026-11-20-phone-walk-4/chat.queue` 的前后截图和桌面的排队记录；`mobile/test/busy.test.ts` 覆盖 Codex 的组合，修后真机未验 |
| 11-20 | build 1479 的 Codex 会话里，手机和电脑均显示已中断，测试回合的 ping 子进程仍运行超过 30 秒 | 真 CLI | 真 Codex 的回合状态和子命令寿命分别变化 | 宿主等 Codex 重画后台终端提示再回报。后台仍在时明确提示，并保留会话中的后台服务。0.171.0 可以按后台进程 ID 停进程，但正在运行的命令查不到回合归属，自动结束本轮子命令仍待解决 | 本机走查 `2026-11-20-phone-walk` 的 `chat.stop`。真 Codex 0.171.0 单独复现过 Esc 后 sleep 继续运行。宿主回归 `remote_stop_reports_a_command_still_running_after_codex_logs_the_interrupt`，build 1537 手机真机复验，点停下后显示「回合已中断，Codex 仍有后台命令在运行」，同一测试 ping PID 仍在。本机证据 `2026-11-20-phone-walk-4/chat.stop` 和 `codex-stop-process.json` |
| 11-11 | 英文界面「我的」页额度写成「Codex This week 97%」，窗口名在句中却大写开头 | 真实的量和时长 | 网页版样例数据没有额度读数，这一行在网页版上根本不出现 | 句中的窗口名首字母改小写（`shortWindow` 挪进 `ui/parse.ts`） | `test/i18n.test.ts`「a quota window named mid-line…」 |
| 11-12 | 对话里比屏幕宽的表格左右滑不动，第二列一直被切掉；首页的空间筛选同样是横向滚动却能滑 | 平台差异 | 网页版和测试不跑安卓的触摸分发；表格外面包着长按复制的 Pressable，又在倒置（安卓转 180°）的对话列表里 | 本分支：表格和宽代码块里的内容自己接住触摸，加 `nestedScrollEnabled`。代价是长按表格不再复制整条消息 | 没有自动测试；真机同一张表滑动前后截图（`<本机证据目录>/mooring/2026-11-12-table-scroll/v2-compare.png`） |
| 11-12 | 「终端最后几行」里 Claude 底栏的 `⏵⏵`（bypass permissions 前面那两个）显示成两个方框 | 平台差异 | 安卓等宽字体没有这个字形，网页版和电脑上有 | 代码已修（`36992dba`：换成手机字体有的 `▸` `●`），真机待复验 | 没有；真机截图 `2026-11-12-phone-walk-2/chat.terminal-1.png` |
| 11-17 | Codex 开在窄旁屏（`codex -a on-request -s read-only`）停在命令审批时，手机没认出审批：标题写「等你回答」、卡片只有「程序说在等你」和方向键，看不到命令和允许/拒绝。聊天页第一次发送只出软提示「确定要发，再点一次发送」，第二次发送把消息送进审批框，回车批准了 `touch`，命令执行了 | 真 CLI、宽度 | 识别要求审批问句在同一行、以「?」结尾（`screen_ask.rs` `is_question`、`agents/screen/codex.json` anchor）；旁屏窄，Codex 把问句折成「Would you like to run the」/「following command?」两行。夹具都是宽屏截的；本机 Codex 全局 `approval_policy = never`，平时也不弹审批 | `57e50d1f`（#387）：读屏前把折开的行拼回整行（`screen_lines`），问句可以跨行；底部开着带光标、1 号选项是 Yes 或 Trust 的菜单时，不管认没认出问句，消息都不打进去。RC3 真机复走过了（约 47 列，选项折行、问句没折）。窄窗格里 Codex 的信任框没修，只靠兜底挡住消息；折行的命令在手机上仍按屏幕行分开 | `screen_fixtures` 的 `codex/approval-narrow-wrapped-real.txt`（31 列）、`approval-narrow44-real.txt`（44 列）、`claude/approval-narrow-wrapped-real.txt`；`remote_message_safety::a_wrapped_or_unknown_approval_still_blocks_chat`；真机截图 `2026-11-17-phone-walk/card.sendguard-6.png`、`-8.png`（修前）、`2026-11-17-phone-walk-3/card.sendguard-5.png`～`-7.png`（修后） |
| 11-17 | Claude 命令审批卡片的说明多出半句「to auto mode" below」 | 真 CLI、版本 | Claude Code 审批框新加一行「Tip: auto mode handles these prompts for you — choose "switch to auto mode" below」，在终端里折成两行；解析只去掉了第一行，折下来的半句当成了说明 | #384 按审批框虚线量宽度，判 Tip 的续行；#387 补上「续行首字母不是大写」（31 列时 Tip 末行放不下说明首词，单靠宽度会把说明也删掉）。RC3 真机：100 列终端下说明干净；窄屏只有单元测试 | `screen_ask::tests::a_wrapped_tip_stays_out_of_the_note`、夹具 `claude/approval-narrow-wrapped-real.txt` |
| 11-17 | 审批开着时发消息被挡，提示「它在等你审批，先允许或拒绝，再发送消息」；按允许、命令跑完、状态回到等你验收后，这行红字还一直挂着，直到下一张审批卡片出现才消失 | 时序和进程寿命 | 测试只看挡没挡住，不看审批结束后提示有没有收回 | #384：挡住发送的那行字记下来，挡它的审批或选择框没了就清掉。RC3 真机复验过：按允许、命令跑完后红字收起 | `mobile/test/waits.test.ts`「the line that stopped a send」 |
| 11-17 | 开着面容锁时把 App 切到后台再回来，弹出验证后点取消：屏幕上只剩解锁页，但无障碍树（uiautomator，也就是 TalkBack 读的那份）里仍能读到下面主页的会话标题和目录。冷启动时没有这个问题 | 时序和进程寿命 | 冷启动在解锁前不挂载页面（#330）；热回来时页面已经挂着，锁页只是盖在上面，没对读屏隐藏。测试和截图只看画面 | 没修，只记下 | 没有；真机截图和 UI dump `2026-11-17-phone-walk-2/me.lock-8.png`、`.xml` |
| 11-18 | 新任务页选了不在任何空间里的目录后，「加图片」「从剪贴板粘贴」「接着上次的对话」被底部固定的「开始」栏盖住，点了没反应，要先往上滑 | 平台差异、真实数据 | 选了这种目录会多出「不在任何空间里」提示和「设为新空间」一行，表单变长；网页版和样例数据的目录都在空间里，表单够短 | 本分支（继 `5f06f862` 统一底部输入框）：把底部输入框放进 `ScrollView` 外的独立不重叠 `footer` 容器，给 `ScrollView` 加 `minHeight: 0` 和更大底部留白（32 px），兼容 `KeyboardSafe` | `mobile/test/new-task-layout.test.ts`；真机待复验 `new.task` 非空间目录 |
| 11-18 | 新任务页滚动时点了表单里的位置，误点到「把 … 设为新空间」，电脑上真的多了一个空间，没有确认 | 真实数据 | 这一行只在目录不在任何空间里时出现，样例数据里没有；按一下就直接新建，不问 | 没修，只记下 | 没有；`remote-log.jsonl` 13:27 的 addspace |
| 11-18 | 批准计划后 Claude 退回逐个确认（电脑上是 manual mode），手机对话设置里权限还写「只做计划」；打开权限列表时「正在用」又标在逐个确认上，两处不一致 | 真 CLI | 权限那一行显示手机上次设的值，没跟着 CLI 自己切的模式走；测试只测手机设一次之后的显示 | 本分支：打开 `+` 设置页时对空闲 Claude 静默按 `modes` 对齐实时权限，`ModeSheet` 读到或切完权限时同步更新设置行；一旦服务端卡片、轮次或会话前进自动清除本地对齐值 | `mobile/test/modes.test.ts`（live permission sync 与 silent probe）；真机待复验 `chat.sheet` |
| 11-18 | 手机上开 Codex 新任务，如果同目录另一个 Codex 窗格的画面上正好有同一句任务原文（走查时从那个窗格复制来的），新终端一直不绑：agent、标题都是空，手机写「codex · 空闲 · 未关联对话」，发不了消息 | 真 CLI、真实数据 | 按画面认对话时，一个对话对得上两个同目录窗格，就按设计哪个都不绑；测试里不会两个窗格同时显示同一句 | 没修，只记下（mooring-25 查实原因，RC4 记非阻断） | 没有；真机截图 `2026-11-18-phone-walk/new.task-11.png`、`-12.png` |
| 11-18 | Claude 里点「立刻发送」后紧接着中断，消息留在待确认气泡；用深链切到另一个 Codex 测试会话，新标题、历史、审批已经切换，旧 Claude 的气泡仍显示「已立刻发送」，直到 Codex 回复后还在 | 时序和进程寿命 | 普通走查先退回首页再进另一段对话，未覆盖同一个聊天页面直接换深链参数；`chat.tsx` 的历史会重读，但 `pending` 和输入组件状态仍属于同一个 React 实例 | 待发送气泡改为按电脑和终端存（`mobile/src/store/pending.ts`），换会话不带过去，切回来还在；输入框草稿和已选图片仍属于聊天页面，没改。实测的是 v0.1.3（`234772d2`）；未观察到文字实际发给另一会话，不能把显示串话说成命令串发 | `mobile/test/pending.test.ts`，真机未复验；本地私有证据 `<本机证据目录>/mooring/2026-11-18-phone-walk-2/card.sendguard-1.png`、`card.sendguard-2.png`、`card.reject-2.png`。需复验待发送气泡、草稿和图片在换会话时的归属 |
| 11-19 | 从手机发一张图加一句话给 Claude：缩略图在，但 Claude 只收到文字、答「没有收到图片」，`[Image #1]` 留在电脑上 Claude 的输入框里，下一条消息才带上；同一流程再发一次就正常读出 WALK 4217（两次里一次失败） | 时序和进程寿命 | 后台先粘图片路径、紧接着发文字加回车，中间不等（`remote.rs` 的 send、`remote/images.rs` 的 paste）；Claude 读文件、换成附件是异步的，机器负载 90～150 时回车先到。11-18 负载低时这一项过了，测试里的假 Agent 不做这一步 | #451：粘完图片后看画面，等新的 `[Image #N]` 出现（Claude 编号往上数，Codex 每条从 #1 数，按编号或标记个数认）再发文字和回车，最多等 5 秒。真 Claude、真 Codex 各发 2 次都带上图，约多等 0.3 秒 | `tests/remote_images.rs` the_words_wait_until_the_cli_shows_the_picture（假 Agent 1 秒后才画出图片标记）；真机截图 `2026-11-19-phone-walk-2/chat.image-*`；修后没在真手机上重走 |
| 11-20 | build 1479 手机里的逐个确认权限说明在 `internet` 后截断，用户看不到后续权限条件 | 真机排版、真实说明 | 权限选项说明和模型说明共用两行上限；短文案样例覆盖不到 | 说明按可用宽度完整换行。build 1537 手机真机看到「逐个确认」读到 outside the workspace | 本机走查 `2026-11-20-phone-walk` 的 `chat.sheet`，修后 `2026-11-20-phone-walk-4/chat.sheet-1.png`；截图不进仓库 |
| 11-25 | Codex 提问改成先发不等待的问题（`request_user_input_async`），再 `clock.sleep` 等最多 60 秒：电脑和手机都显示「在跑」，手机步骤只写「sleep 还没结束」，问题和选项是普通文字，没有能点的提问卡片；Claude 的提问卡片照常 | 真 CLI | 认提问只认会等回答的 `request_user_input`；新版 Codex 换了做法，假 Agent 和旧夹具都还是旧做法 | 本分支：识别 `request_user_input_async` 工具调用与事件进入 `Waiting` 并提取选项，自身成功回执及紧随其后的 `clock.sleep` 不把状态覆回 `Running`；用户回复、继续执行其他工具、回合完成或中断时正常离开等待（`RULES` 升至 23 重建旧态） | `content::tests::async_question_tests`、`content::db::db_tests`；真机待复验 Codex `card.question` |
| 11-25 | 工具调用详情的命令标题只写 `&&` 后半段：`echo "phone-walk plan line" >> notes.txt && cat notes.txt` 标成 `cat notes.txt`，写文件的那一步要点「输入」才看得到 | 真实数据 | `command_gist` 把 `echo` 一律当噪音跳过（为了 `echo ---; git status` 这类），测试里没有用 echo 写文件的命令 | 只打印的 echo/printf 照旧跳过；写文件的（`>`、`>>`，不算 `/dev/null`、`>&2`、`2>`）算命令本身，标题带上写到哪个文件；任何命令把输出写进文件也带上 `> 文件` | `fibo-core` content::tests::a_running_turn_reads_as_words_not_a_raw_command；修后没在真手机上重走 |
| 11-26 | 没装 Claude hook 时，Claude 2.1.326 在 65 列的窄分屏里停在计划菜单「Would you like to proceed?」：菜单只露出 1–3 项，底部是「↑ 2 more lines」和「ctrl+g to edit in VS Code · 计划文件路径」。电脑和手机一直显示「在跑」，手机没有计划卡片，没法批准 | 真 CLI | 以前走查的电脑装了 hook，计划走 PermissionRequest；读屏规则只认底部的审批或选择题提示，没见过这种滚动过的菜单 | #593：`claude.json` 加一条 plan 规则（等你回答，不当审批：1 号会切到全部放行），手机给看终端加 ↑ ↓ 回车 | `tests/screen_fixtures.rs` 的 `claude/plan-narrow-real.txt`（走查原屏）和 `plan-wide-real.txt`；真机待下次换包后复验 |
| 11-26 | Claude 在跑时，对话底部的在跑区块只有步骤（✓ / · 和电脑一致），没有「步骤 / 终端」切换。电脑的 hello 里有 `read` 和 `toolslast`，标题栏「终端最后几行」能读出画面 | —— | 不是 bug：#589（11-25）有意去掉了切换，在跑的调用排进对话流，看画面走标题栏 `>_`；这次走查装的已是 #589 的包 | 无需修 | `walkthrough.md` 的 `chat.live` 一行写明「没有「步骤 / 终端」切换」 |
| 11-26 | 审批卡片的说明多了一截残字 `to auto mode" below`，是终端菜单第 3 项「Yes, and switch to auto mode」折行后的尾巴；另外等审批、等回答期间，自己那条消息一直显示「发送中…」，这一轮结束才消失 | 真 CLI | 65 列窄分屏里 Ink 框留右边距，Tip 在 62 列折行后 `62+1+2=65` 逃过旧宽度判断；Claude 等审批/提问期间未把用户消息冲进日志前，已送达的空闲消息仍挂在「发送中…」 | 本分支：`screen_ask::without_tip` 计入右侧边距与未闭合引号续行（同步覆盖无虚线布局），彻底滤掉 `to auto mode" below`；手机端 `send` 成功后标记已送达，进入在跑/等审批/等回答或新轮次即取消「发送中…」并在等待期间保活至日志落盘 | `screen_fixtures` 的 `claude/approval-wrapped-65col.txt`、`screen_ask::extra_tests::wrapped_auto_mode_tip_stays_out_of_note_at_65_cols_and_wider`、`mobile/test/pending.test.ts`；真机待复验 `card.approve`、`card.question` |
| 11-26 | 在跑的第一分钟，走查脚本读不到屏幕：`texts` 空，`tap` 按文字找不到「发送」；`uiautomator dump` 报 could not get idle state | 平台差异 | dump 要等屏幕静止 1 秒，在跑那行「干了 N 秒」每秒变一次（#589 加的计时）；电脑上的测试和网页版不经过 uiautomator | 走查脚本读不到时每 2 秒重试，最多 80 秒（过了一分钟计时改按分钟变）；截图附带的 dump 不等 | 没有自动测试；本地走查 `2026-11-26-phone-walk` 的 `chat.queue`、`chat.live` 手动截图 |
| 11-26 | 在跑区块里调用的说明被从中间剪掉：「Ping localhost 120 times, show summary」显示成「Ping localhost 1…s, show summary」，数字没了 | 真实的量和时长 | 测试数据的说明都很短，一行放得下；中间省略原是给命令留首尾的 | 有说明时末尾省略，只剩命令时仍中间省略 | `mobile/test/tools.test.ts` 的 a running step in its one line |
| 11-28 | 语音输入的麦克风显示出来，一点就报「系统的语音识别用不了：Other client side errors.」 | 平台差异 | 单测和网页都没有安卓的识别服务；OPPO（ColorOS，安卓 16）系统不给第三方识别服务，唯一列出来的是 Claude App 自己的、要系统权限才绑得上，系统默认识别服务为空，`isRecognitionAvailable()` 却说有 | 安卓上还要有系统默认识别服务才显示麦克风；识别器报 client / service-not-allowed 后本次不再显示，提示改用输入法语音键 | 没有自动测试；本地走查 `2026-11-28-phone-walk` 的 `chat.voice` |
| 11-28 | 手机录音交给电脑转文字，开头多出「优优独播剧场——YoYo Television Series Exclusive」 | 真实的量和时长 | whisper 遇到开头一段只有底噪会编出训练数据里的片头字幕；电脑合成的语音和合成噪声都复现不出来，只有真手机录音的底噪会 | 电脑端识别开 VAD（silero）跳过没人说话的部分、加 `-sns`；只有噪声的录音回空 | 没有自动测试；本地走查 `2026-11-28-phone-walk-5` 的 `chat.voice`（先停 3 秒再说） |
| 11-28 | vivo（安卓 16）上麦克风变绿，说话一个字都不出，也不报错 | 平台差异 | vivo 登记了默认识别服务（`com.vivo.ai.copilot` 的 CopilotRecognitionService），`isRecognitionAvailable()` 和默认服务都说有；它收到请求后既不回「开始听」也不报错。安卓 13+ 的连续模式把 App 的录音流交给识别服务，只有谷歌的服务接这个 | 只对谷歌的识别服务用连续模式，其他服务自己录音、一句一句重启；3 秒内没回「开始听」就当用不了，改成录音交给电脑，并直接开始录 | 没有自动测试；本地走查 `2026-11-28-phone-walk-7` 的 `chat.voice`（vivo V2352A） |
| 11-28 | 录音交给电脑转文字，开头的「帮我…」成了「我…」，两台手机都这样 | 真实的量和时长 | 开头的静音被 VAD 裁掉时，默认只给人声留 30 ms 余量，第一个音节的开头被一起裁掉；没有开头静音的合成语音复现不出来 | whisper 的 VAD 余量设成 300 ms（`-vp 300`） | 没有自动测试；本地走查 `2026-11-28-phone-walk-7` 的 `chat.voice`，电脑上用 1.5 秒和 3 秒开头静音复现 |
| 11-29 | 说话状态里点键盘键，点中了停下，停掉了一段正在跑的对话 | 真数据、时序 | 测试和截图都是 Agent 没在跑的时候；说话状态起初没有发送键，Agent 在跑时停下键才冒出来，把键盘键挤到左边一格，手指（和 adb 点按的坐标）还落在原来那格 | 两种状态键位一样：麦克风/键盘键同一格，发送/停下始终在最右 | 没有自动测试；`chat.voice` 走查里 Agent 在跑时看一眼键位 |

11-05 之前的实测详情见 [v2-plan.md](v2-plan.md) 的「真机实测查出的问题」和「真机实测后留下的四件事」。

## 卡片说等审批，屏幕上却没有

屏幕一变就没了，事后看不出当时读到了什么。运行目录的 `screen-waits.jsonl` 记着每次判成等待的时间、终端、命中的规则、问题和屏幕底部 16 行，以及它何时结束：

```sh
tail -20 ~/.local/share/keepline-workbench/screen-waits.jsonl
```

11-07 的一张卡片是这样：bypass 模式、记录里没有审批、也没有子 Agent，却写着「Do you want to proceed?」。怀疑是运行中命令的输出被当成了审批框，未证实。到 11-21 没再出现就关掉这件事。

## 怎么走真机（安卓）

每次都走 [walkthrough.md](walkthrough.md) 的整张清单：用 `scripts/phone-walk.py` 截图、记结果、出报告。下面是底层的 adb 命令。

手机用 USB 连着电脑，在 App 里已经配对。`adb` 在 `~/Library/Android/sdk/platform-tools/adb`，不在 PATH 里。

```sh
A=~/Library/Android/sdk/platform-tools/adb
$A devices -l                                          # 看连着没有
$A shell dumpsys window | grep -E 'mCurrentFocus|isKeyguardShowing'   # 解锁了吗，前台是谁
$A exec-out screencap -p > shot.png                    # 看屏幕
$A shell uiautomator dump /sdcard/w.xml && $A exec-out cat /sdcard/w.xml   # 取元素文字和坐标
$A shell input tap <x> <y>                             # 点
```

React Native 的文字在 `uiautomator` 里读得到，按文字找 `bounds` 取中心点，比从截图估坐标准。

顺序：

1. 在真实后台上开一个会话，目录用临时目录，让它做无害的事（`echo`），这样卡片内容一眼能认出是测试。
2. 从手机首页点进去，每一步看截图，也用 `mooring list`、`mooring read` 对照电脑上的结果。
3. **把版本交接也走一遍：** 换 App、更新插件之后马上再点一次。11-07 那个问题只有这样才看得到。
4. 收尾：关掉测试终端，删掉测试会话和临时目录。

约束：

- 只操作 Mooring，只点自己开的测试项。真实会话的按钮不能点。
- 手机截图可能有私人内容，放临时目录，不进仓库。要进仓库的另外裁剪、确认。
- 「以后都允许」这类会留下放行规则的按钮，除非正好在测它，否则不点；点了要查清楚写到了哪里。

iOS 真机还没走过完整流程。
