/* Portable TCP/UDP networking shim for std:net and std:http (POSIX + Win32). */
#include "rt_net.h"

#include <errno.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <winsock2.h>
#include <ws2tcpip.h>
#if defined(_MSC_VER) || defined(__clang__)
#pragma comment(lib, "ws2_32.lib")
#endif
typedef SOCKET eris_sock_t;
#define ERIS_BAD_SOCK INVALID_SOCKET
#define eris_close_sock(s) closesocket(s)
typedef int eris_socklen_t;
#if defined(_MSC_VER)
#define ERIS_NET_TLS __declspec(thread)
#else
#define ERIS_NET_TLS _Thread_local
#endif
static INIT_ONCE g_wsa_once = INIT_ONCE_STATIC_INIT;
static BOOL CALLBACK wsa_init_cb(PINIT_ONCE once, PVOID param, PVOID *ctx) {
    (void)once; (void)param; (void)ctx;
    WSADATA wsa;
    return WSAStartup(MAKEWORD(2, 2), &wsa) == 0 ? TRUE : FALSE;
}
static int net_init(void) {
    return InitOnceExecuteOnce(&g_wsa_once, wsa_init_cb, NULL, NULL) ? 0 : -1;
}
static int net_last_errno(void) { return WSAGetLastError(); }
#else
#include <arpa/inet.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <poll.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>
typedef int eris_sock_t;
#define ERIS_BAD_SOCK (-1)
#define eris_close_sock(s) close(s)
typedef socklen_t eris_socklen_t;
#define ERIS_NET_TLS _Thread_local
static int net_init(void) { return 0; }
static int net_last_errno(void) { return errno; }
#endif

static ERIS_NET_TLS char g_net_err[256] = "";

static void net_set_err(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(g_net_err, sizeof(g_net_err), fmt, ap);
    va_end(ap);
}

static int net_set_timeouts(eris_sock_t sock, int32_t timeout_ms) {
#ifdef _WIN32
    DWORD tv = timeout_ms > 0 ? (DWORD)timeout_ms : 0;
    if (setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO, (const char *)&tv, (int)sizeof(tv)) != 0) return -1;
    if (setsockopt(sock, SOL_SOCKET, SO_SNDTIMEO, (const char *)&tv, (int)sizeof(tv)) != 0) return -1;
#else
    struct timeval tv;
    tv.tv_sec = timeout_ms / 1000;
    tv.tv_usec = (timeout_ms % 1000) * 1000;
    if (setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO, &tv, (socklen_t)sizeof(tv)) != 0) return -1;
    if (setsockopt(sock, SOL_SOCKET, SO_SNDTIMEO, &tv, (socklen_t)sizeof(tv)) != 0) return -1;
#endif
    return 0;
}

static int net_set_nonblocking(eris_sock_t sock, int enable) {
#ifdef _WIN32
    u_long mode = enable ? 1UL : 0UL;
    return ioctlsocket(sock, FIONBIO, &mode) == 0 ? 0 : -1;
#else
    int flags = fcntl(sock, F_GETFL, 0);
    if (flags < 0) return -1;
    if (enable) {
        flags |= O_NONBLOCK;
    } else {
        flags &= ~O_NONBLOCK;
    }
    return fcntl(sock, F_SETFL, flags) == 0 ? 0 : -1;
#endif
}

#ifndef _WIN32
static int64_t net_monotonic_ms(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) return 0;
    return (int64_t)ts.tv_sec * 1000 + (int64_t)(ts.tv_nsec / 1000000);
}
#endif

static int net_socket_so_error(eris_sock_t sock) {
    int err = 0;
#ifdef _WIN32
    int len = (int)sizeof(err);
    if (getsockopt(sock, SOL_SOCKET, SO_ERROR, (char *)&err, &len) != 0) return -1;
#else
    socklen_t len = (socklen_t)sizeof(err);
    if (getsockopt(sock, SOL_SOCKET, SO_ERROR, &err, &len) != 0) return -1;
#endif
    return err;
}

static int net_connect_with_timeout(eris_sock_t sock, const struct sockaddr *addr,
                                    eris_socklen_t addrlen, int32_t timeout_ms,
                                    const char *host, int32_t port) {
    if (net_set_nonblocking(sock, 1) != 0) {
        net_set_err("tcp connect(%s:%d) nonblocking setup failed (errno=%d)",
                    host ? host : "*", (int)port, net_last_errno());
        return -1;
    }
    int rc = connect(sock, addr, addrlen);
    if (rc == 0) {
        net_set_nonblocking(sock, 0);
        return 0;
    }
#ifdef _WIN32
    int err = WSAGetLastError();
    if (err == WSAEWOULDBLOCK || err == WSAEINPROGRESS || err == WSAEALREADY) {
        fd_set wfds;
        FD_ZERO(&wfds);
        FD_SET(sock, &wfds);
        struct timeval tv;
        tv.tv_sec = timeout_ms / 1000;
        tv.tv_usec = (timeout_ms % 1000) * 1000;
        int sel = select(0, NULL, &wfds, NULL, &tv);
        if (sel == 0) {
            net_set_nonblocking(sock, 0);
            net_set_err("tcp connect(%s:%d) timed out after %d ms",
                        host ? host : "*", (int)port, (int)timeout_ms);
            return -1;
        }
        if (sel == SOCKET_ERROR) {
            int serr = WSAGetLastError();
            net_set_nonblocking(sock, 0);
            net_set_err("tcp connect(%s:%d) select failed (errno=%d)",
                        host ? host : "*", (int)port, serr);
            return -1;
        }
        int soerr = net_socket_so_error(sock);
        net_set_nonblocking(sock, 0);
        if (soerr != 0) {
            if (soerr < 0) soerr = WSAGetLastError();
            net_set_err("tcp connect(%s:%d) failed (errno=%d)",
                        host ? host : "*", (int)port, soerr);
            return -1;
        }
        return 0;
    }
    net_set_nonblocking(sock, 0);
    net_set_err("tcp connect(%s:%d) failed (errno=%d)", host ? host : "*", (int)port, err);
    return -1;
#else
    if (errno == EINPROGRESS) {
        struct pollfd pfd;
        pfd.fd = sock;
        pfd.events = POLLOUT;
        pfd.revents = 0;
        int64_t deadline = net_monotonic_ms() + (int64_t)timeout_ms;
        for (;;) {
            int64_t remaining = deadline - net_monotonic_ms();
            if (remaining <= 0) {
                net_set_err("tcp connect(%s:%d) timed out after %d ms",
                            host ? host : "*", (int)port, (int)timeout_ms);
                return -1;
            }
            int wait_ms = remaining > 2147483647 ? 2147483647 : (int)remaining;
            int pr = poll(&pfd, 1, wait_ms);
            if (pr > 0) {
                int soerr = net_socket_so_error(sock);
                net_set_nonblocking(sock, 0);
                if (soerr != 0) {
                    if (soerr < 0) soerr = errno;
                    net_set_err("tcp connect(%s:%d) failed (errno=%d)",
                                host ? host : "*", (int)port, soerr);
                    return -1;
                }
                return 0;
            }
            if (pr == 0) {
                net_set_err("tcp connect(%s:%d) timed out after %d ms",
                            host ? host : "*", (int)port, (int)timeout_ms);
                return -1;
            }
            if (errno == EINTR) continue;
            int perr = errno;
            net_set_err("tcp connect(%s:%d) poll failed (errno=%d)",
                        host ? host : "*", (int)port, perr);
            return -1;
        }
    }
    int cerr = errno;
    net_set_nonblocking(sock, 0);
    net_set_err("tcp connect(%s:%d) failed (errno=%d)", host ? host : "*", (int)port, cerr);
    return -1;
#endif
}

const char *eris_net_last_error_c(void) {
    return g_net_err;
}

static int resolve_addrs(const char *host, int32_t port, int socktype, struct addrinfo **out) {
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = socktype;
    hints.ai_flags = AI_PASSIVE;
    char port_str[16];
    snprintf(port_str, sizeof(port_str), "%d", (int)port);
    const char *node = (host && host[0] != '\0') ? host : NULL;
    int rc = getaddrinfo(node, port_str, &hints, out);
    if (rc != 0) {
        net_set_err("getaddrinfo(%s:%d) failed: %s", node ? node : "*", (int)port, gai_strerror(rc));
        return -1;
    }
    return 0;
}

int64_t eris_net_tcp_listen_c(const char *host, int32_t port, int32_t backlog) {
    if (net_init() != 0) {
        net_set_err("network init failed");
        return -1;
    }
    struct addrinfo *res = NULL;
    if (resolve_addrs(host, port, SOCK_STREAM, &res) != 0) return -1;
    eris_sock_t sock = ERIS_BAD_SOCK;
    for (struct addrinfo *p = res; p != NULL; p = p->ai_next) {
        sock = socket(p->ai_family, p->ai_socktype, p->ai_protocol);
        if (sock == ERIS_BAD_SOCK) continue;
        int opt = 1;
        setsockopt(sock, SOL_SOCKET, SO_REUSEADDR, (const char *)&opt, (eris_socklen_t)sizeof(opt));
        if (bind(sock, p->ai_addr, (eris_socklen_t)p->ai_addrlen) == 0) {
            if (listen(sock, backlog > 0 ? backlog : 128) == 0) {
                freeaddrinfo(res);
                return (int64_t)sock;
            }
        }
        eris_close_sock(sock);
        sock = ERIS_BAD_SOCK;
    }
    freeaddrinfo(res);
    net_set_err("tcp listen(%s:%d) failed (errno=%d)", host ? host : "*", (int)port, net_last_errno());
    return -1;
}

int32_t eris_net_tcp_local_port_c(int64_t fd) {
    if (fd < 0) return -1;
    struct sockaddr_storage ss;
    eris_socklen_t slen = (eris_socklen_t)sizeof(ss);
    memset(&ss, 0, sizeof(ss));
    if (getsockname((eris_sock_t)fd, (struct sockaddr *)&ss, &slen) != 0) {
        net_set_err("getsockname failed (errno=%d)", net_last_errno());
        return -1;
    }
    if (ss.ss_family == AF_INET) {
        const struct sockaddr_in *sa = (const struct sockaddr_in *)&ss;
        return (int32_t)ntohs(sa->sin_port);
    }
    if (ss.ss_family == AF_INET6) {
        const struct sockaddr_in6 *sa6 = (const struct sockaddr_in6 *)&ss;
        return (int32_t)ntohs(sa6->sin6_port);
    }
    return -1;
}

int64_t eris_net_tcp_accept_c(int64_t listen_fd) {
    if (listen_fd < 0) return -1;
    struct sockaddr_storage ss;
    eris_socklen_t slen = (eris_socklen_t)sizeof(ss);
    eris_sock_t client;
#ifdef _WIN32
    client = accept((eris_sock_t)listen_fd, (struct sockaddr *)&ss, &slen);
#else
    for (;;) {
        slen = (eris_socklen_t)sizeof(ss);
        client = accept((eris_sock_t)listen_fd, (struct sockaddr *)&ss, &slen);
        if (client == ERIS_BAD_SOCK && errno == EINTR) continue;
        break;
    }
#endif
    if (client == ERIS_BAD_SOCK) {
        net_set_err("tcp accept failed (errno=%d)", net_last_errno());
        return -1;
    }
    return (int64_t)client;
}

int64_t eris_net_tcp_connect_c(const char *host, int32_t port) {
    if (!host || host[0] == '\0') {
        net_set_err("tcp connect: empty host");
        return -1;
    }
    if (net_init() != 0) {
        net_set_err("network init failed");
        return -1;
    }
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    char port_str[16];
    snprintf(port_str, sizeof(port_str), "%d", (int)port);
    struct addrinfo *res = NULL;
    int rc = getaddrinfo(host, port_str, &hints, &res);
    if (rc != 0) {
        net_set_err("getaddrinfo(%s:%d) failed: %s", host, (int)port, gai_strerror(rc));
        return -1;
    }
    eris_sock_t sock = ERIS_BAD_SOCK;
    for (struct addrinfo *p = res; p != NULL; p = p->ai_next) {
        sock = socket(p->ai_family, p->ai_socktype, p->ai_protocol);
        if (sock == ERIS_BAD_SOCK) continue;
        if (connect(sock, p->ai_addr, (eris_socklen_t)p->ai_addrlen) == 0) {
            freeaddrinfo(res);
            return (int64_t)sock;
        }
        eris_close_sock(sock);
        sock = ERIS_BAD_SOCK;
    }
    freeaddrinfo(res);
    net_set_err("tcp connect(%s:%d) failed (errno=%d)", host, (int)port, net_last_errno());
    return -1;
}

int64_t eris_net_tcp_connect_timeout_c(const char *host, int32_t port, int32_t timeout_ms) {
    if (timeout_ms <= 0) return eris_net_tcp_connect_c(host, port);
    if (!host || host[0] == '\0') {
        net_set_err("tcp connect: empty host");
        return -1;
    }
    if (net_init() != 0) {
        net_set_err("network init failed");
        return -1;
    }
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    char port_str[16];
    snprintf(port_str, sizeof(port_str), "%d", (int)port);
    struct addrinfo *res = NULL;
    int rc = getaddrinfo(host, port_str, &hints, &res);
    if (rc != 0) {
        net_set_err("getaddrinfo(%s:%d) failed: %s", host, (int)port, gai_strerror(rc));
        return -1;
    }
    eris_sock_t sock = ERIS_BAD_SOCK;
    int attempted = 0;
    for (struct addrinfo *p = res; p != NULL; p = p->ai_next) {
        sock = socket(p->ai_family, p->ai_socktype, p->ai_protocol);
        if (sock == ERIS_BAD_SOCK) continue;
        attempted = 1;
        if (net_connect_with_timeout(sock, p->ai_addr, p->ai_addrlen, timeout_ms, host, port) == 0) {
            freeaddrinfo(res);
            return (int64_t)sock;
        }
        eris_close_sock(sock);
        sock = ERIS_BAD_SOCK;
    }
    freeaddrinfo(res);
    if (!attempted) {
        net_set_err("tcp connect(%s:%d) failed (errno=%d)", host, (int)port, net_last_errno());
    }
    return -1;
}

int32_t eris_net_tcp_set_timeout_c(int64_t fd, int32_t timeout_ms) {
    if (fd < 0 || timeout_ms < 0) return -1;
    if (net_set_timeouts((eris_sock_t)fd, timeout_ms) != 0) {
        net_set_err("tcp set timeout failed (errno=%d)", net_last_errno());
        return -1;
    }
    return 0;
}

int64_t eris_net_tcp_read_c(int64_t fd, uint8_t *buf, int64_t len) {
    if (fd < 0 || !buf || len <= 0) return len == 0 ? 0 : -1;
#ifdef _WIN32
    int chunk = len > 0x7FFFFFFFLL ? 0x7FFFFFFF : (int)len;
    int n = recv((eris_sock_t)fd, (char *)buf, chunk, 0);
    if (n < 0) {
        int rerr = net_last_errno();
        if (rerr == WSAETIMEDOUT || rerr == WSAEWOULDBLOCK) {
            net_set_err("tcp read timed out");
            return -1;
        }
        net_set_err("tcp read failed (errno=%d)", rerr);
        return -1;
    }
    return (int64_t)n;
#else
    for (;;) {
        ssize_t n = recv((eris_sock_t)fd, buf, (size_t)len, 0);
        if (n < 0) {
            if (errno == EINTR) continue;
            int rerr = errno;
            if (rerr == EAGAIN || rerr == EWOULDBLOCK) {
                net_set_err("tcp read timed out");
                return -1;
            }
            net_set_err("tcp read failed (errno=%d)", rerr);
            return -1;
        }
        return (int64_t)n;
    }
#endif
}

int64_t eris_net_tcp_write_c(int64_t fd, const uint8_t *buf, int64_t len) {
    if (fd < 0 || (!buf && len > 0) || len < 0) return -1;
    if (len == 0) return 0;
    int64_t total = 0;
    while (total < len) {
#ifdef _WIN32
        int64_t rem = len - total;
        int chunk = rem > 0x7FFFFFFFLL ? 0x7FFFFFFF : (int)rem;
        int n = send((eris_sock_t)fd, (const char *)(buf + total), chunk, 0);
        if (n <= 0) {
            int werr = net_last_errno();
            if (n < 0 && (werr == WSAETIMEDOUT || werr == WSAEWOULDBLOCK)) {
                net_set_err("tcp write timed out");
                return -1;
            }
            net_set_err("tcp write failed (errno=%d)", werr);
            return -1;
        }
        total += (int64_t)n;
#else
#ifdef MSG_NOSIGNAL
        ssize_t n = send((eris_sock_t)fd, buf + total, (size_t)(len - total), MSG_NOSIGNAL);
#else
        ssize_t n = send((eris_sock_t)fd, buf + total, (size_t)(len - total), 0);
#endif
        if (n < 0) {
            if (errno == EINTR) continue;
            int werr = errno;
            if (werr == EAGAIN || werr == EWOULDBLOCK) {
                net_set_err("tcp write timed out");
                return -1;
            }
            net_set_err("tcp write failed (errno=%d)", werr);
            return -1;
        }
        if (n == 0) {
            net_set_err("tcp write returned 0");
            return -1;
        }
        total += (int64_t)n;
#endif
    }
    return total;
}

void eris_net_tcp_close_c(int64_t fd) {
    if (fd >= 0) eris_close_sock((eris_sock_t)fd);
}

int64_t eris_net_udp_bind_c(const char *host, int32_t port) {
    if (net_init() != 0) {
        net_set_err("network init failed");
        return -1;
    }
    struct addrinfo *res = NULL;
    if (resolve_addrs(host, port, SOCK_DGRAM, &res) != 0) return -1;
    eris_sock_t sock = ERIS_BAD_SOCK;
    for (struct addrinfo *p = res; p != NULL; p = p->ai_next) {
        sock = socket(p->ai_family, p->ai_socktype, p->ai_protocol);
        if (sock == ERIS_BAD_SOCK) continue;
        if (bind(sock, p->ai_addr, (eris_socklen_t)p->ai_addrlen) == 0) {
            freeaddrinfo(res);
            return (int64_t)sock;
        }
        eris_close_sock(sock);
        sock = ERIS_BAD_SOCK;
    }
    freeaddrinfo(res);
    net_set_err("udp bind(%s:%d) failed (errno=%d)", host ? host : "*", (int)port, net_last_errno());
    return -1;
}

int64_t eris_net_udp_send_to_c(int64_t fd, const char *host, int32_t port, const uint8_t *buf, int64_t len) {
    if (fd < 0 || !host || (!buf && len > 0) || len < 0) return -1;
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_DGRAM;
    char port_str[16];
    snprintf(port_str, sizeof(port_str), "%d", (int)port);
    struct addrinfo *res = NULL;
    int rc = getaddrinfo(host, port_str, &hints, &res);
    if (rc != 0) {
        net_set_err("udp getaddrinfo(%s:%d) failed: %s", host, (int)port, gai_strerror(rc));
        return -1;
    }
#ifdef _WIN32
    int n = sendto((eris_sock_t)fd, (const char *)buf, (int)len, 0, res->ai_addr, (eris_socklen_t)res->ai_addrlen);
#else
    ssize_t n = sendto((eris_sock_t)fd, buf, (size_t)len, 0, res->ai_addr, (eris_socklen_t)res->ai_addrlen);
#endif
    freeaddrinfo(res);
    if (n < 0) {
        net_set_err("udp sendto failed (errno=%d)", net_last_errno());
        return -1;
    }
    return (int64_t)n;
}

int64_t eris_net_udp_recv_from_c(int64_t fd, uint8_t *buf, int64_t len) {
    if (fd < 0 || !buf || len <= 0) return -1;
    struct sockaddr_storage ss;
    eris_socklen_t slen = (eris_socklen_t)sizeof(ss);
#ifdef _WIN32
    int n = recvfrom((eris_sock_t)fd, (char *)buf, (int)len, 0, (struct sockaddr *)&ss, &slen);
    if (n < 0) {
        net_set_err("udp recvfrom failed (errno=%d)", net_last_errno());
        return -1;
    }
    return (int64_t)n;
#else
    for (;;) {
        ssize_t n = recvfrom((eris_sock_t)fd, buf, (size_t)len, 0, (struct sockaddr *)&ss, &slen);
        if (n < 0) {
            if (errno == EINTR) continue;
            net_set_err("udp recvfrom failed (errno=%d)", errno);
            return -1;
        }
        return (int64_t)n;
    }
#endif
}

void eris_net_udp_close_c(int64_t fd) {
    if (fd >= 0) eris_close_sock((eris_sock_t)fd);
}
