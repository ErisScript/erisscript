#ifndef ERIS_RT_NET_H
#define ERIS_RT_NET_H

#include <stdint.h>

int64_t eris_net_tcp_listen_c(const char *host, int32_t port, int32_t backlog);
int32_t eris_net_tcp_local_port_c(int64_t fd);
int64_t eris_net_tcp_accept_c(int64_t listen_fd);
int64_t eris_net_tcp_connect_c(const char *host, int32_t port);
int64_t eris_net_tcp_connect_timeout_c(const char *host, int32_t port, int32_t timeout_ms);
int32_t eris_net_tcp_set_timeout_c(int64_t fd, int32_t timeout_ms);
int64_t eris_net_tcp_read_c(int64_t fd, uint8_t *buf, int64_t len);
int64_t eris_net_tcp_write_c(int64_t fd, const uint8_t *buf, int64_t len);
void eris_net_tcp_close_c(int64_t fd);

int64_t eris_net_udp_bind_c(const char *host, int32_t port);
int64_t eris_net_udp_send_to_c(int64_t fd, const char *host, int32_t port, const uint8_t *buf, int64_t len);
int64_t eris_net_udp_recv_from_c(int64_t fd, uint8_t *buf, int64_t len);
void eris_net_udp_close_c(int64_t fd);

const char *eris_net_last_error_c(void);

#endif
