// Rust libc exposes proc_fdinfo but not the unions returned by proc_pidfdinfo.
// Read those with the SDK that builds the host, without copying their ABI into Rust.
#include <arpa/inet.h>
#include <errno.h>
#include <libproc.h>
#include <netinet/in.h>
#include <stdbool.h>
#include <string.h>

int fibo_vnode_path(int pid, int fd, unsigned char *path, size_t capacity) {
    struct vnode_fdinfowithpath file;
    int n = proc_pidfdinfo(pid, fd, PROC_PIDFDVNODEPATHINFO, &file, sizeof(file));
    if (n <= 0) return -errno;
    if (n != sizeof(file)) return -EIO;

    size_t len = strnlen(file.pvip.vip_path, sizeof(file.pvip.vip_path));
    if (len == sizeof(file.pvip.vip_path) || len > capacity) return -ENAMETOOLONG;
    memcpy(path, file.pvip.vip_path, len);
    return (int)len;
}

// Return the local listening port or a connected loopback peer's port, in host
// byte order. Other sockets give no evidence about a shell's local server.
int fibo_tcp_port(int pid, int fd, bool *listening) {
    struct socket_fdinfo socket;
    int n = proc_pidfdinfo(pid, fd, PROC_PIDFDSOCKETINFO, &socket, sizeof(socket));
    if (n <= 0) return -errno;
    if (n != sizeof(socket)) return -EIO;
    if (socket.psi.soi_kind != SOCKINFO_TCP) return 0;

    const struct tcp_sockinfo *tcp = &socket.psi.soi_proto.pri_tcp;
    const struct in_sockinfo *ip = &tcp->tcpsi_ini;
    *listening = tcp->tcpsi_state == TSI_S_LISTEN;
    if (*listening) return ntohs(ip->insi_lport);
    if (tcp->tcpsi_state != TSI_S_ESTABLISHED) return 0;

    if (ip->insi_vflag & INI_IPV4) {
        if ((ntohl(ip->insi_faddr.ina_46.i46a_addr4.s_addr) >> 24) != IN_LOOPBACKNET) return 0;
    } else if (ip->insi_vflag & INI_IPV6) {
        const struct in6_addr *peer = &ip->insi_faddr.ina_6;
        if (!IN6_IS_ADDR_LOOPBACK(peer) &&
            !(IN6_IS_ADDR_V4MAPPED(peer) && peer->s6_addr[12] == IN_LOOPBACKNET)) return 0;
    } else {
        return 0;
    }
    return ntohs(ip->insi_fport);
}
