# Sends one ntfy notification (https://docs.ntfy.sh/publish/): POST <server>/<topic>, the
# message as the body. Fibo keeps what this prints on stderr when it fails, so nothing
# here prints the topic, the token or the message, and none is an argument of a program:
# curl reads its address and headers from fd 3 and the message from standard input.
LC_ALL=C
export LC_ALL

fail() {
    printf '%s\n' "$1" >&2
    exit 1
}

case "$MOORING_EVENT" in
    waiting) what='有会话在等你' ;;
    error) [ "$MOORING_OPTION_ON_ERROR" = 1 ] || exit 0; what='有会话出错了' ;;
    done) [ "$MOORING_OPTION_ON_DONE" = 1 ] || exit 0; what='有会话做完了一轮' ;;
    *) exit 0 ;;
esac

server=${MOORING_OPTION_SERVER%/}
topic=$MOORING_OPTION_TOPIC
token=$MOORING_OPTION_TOKEN

# Only plain characters get into curl's config, so no value can end its quotes and add an
# option of its own.
[ -n "$topic" ] || fail '还没填主题：在 设置 › 插件 › ntfy 提醒 里填'
case "$topic" in *[!A-Za-z0-9_-]*) fail '主题只能用字母、数字、- 和 _' ;; esac
[ "${#topic}" -le 64 ] || fail '主题最多 64 个字符'
case "$server" in
    http://?* | https://?*) ;;
    *) fail '服务器地址要以 https:// 或 http:// 开头' ;;
esac
case "$server" in *[!A-Za-z0-9._~:/%\[\]-]*) fail '服务器地址里有不认识的字符' ;; esac
case "$token" in *[!A-Za-z0-9._~+/=-]*) fail '访问令牌里有不认识的字符' ;; esac
command -v curl >/dev/null 2>&1 || fail '找不到 curl'

message=$what
[ -z "$MOORING_SPACE" ] || message="$message · $MOORING_SPACE"
if [ "$MOORING_OPTION_SHOW_TEXT" = 1 ]; then
    [ -z "$MOORING_TITLE" ] || message="$message
$MOORING_TITLE"
    [ -z "$MOORING_DETAIL" ] || message="$message
$MOORING_DETAIL"
fi

config() {
    printf 'url = "%s/%s"\n' "$server" "$topic"
    [ -z "$token" ] || printf 'header = "Authorization: Bearer %s"\n' "$token"
}
code=$(
    config | {
        printf '%s' "$message" | curl -s --globoff --proto '=http,https' \
            --connect-timeout 4 -m 8 -o /dev/null -w '%{http_code}' \
            -H 'Content-Type: text/plain; charset=utf-8' --data-binary @- -K /dev/fd/3 2>/dev/null
    } 3<&0
)
case "$code" in
    200) ;;
    '' | 000) fail '没连上 ntfy 服务器，或者 8 秒内没有回应' ;;
    3??) fail "ntfy 服务器要求换个地址（HTTP $code）：检查是不是该写 https://" ;;
    401 | 403) fail "ntfy 服务器不让发（HTTP $code）：检查主题和访问令牌" ;;
    429) fail 'ntfy 服务器说发得太多了（HTTP 429）' ;;
    *) fail "ntfy 服务器没收下（HTTP $code）" ;;
esac
