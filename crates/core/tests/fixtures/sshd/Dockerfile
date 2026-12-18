# sshd garde la première valeur lue : nos réglages passent par sshd_config.d
# (inclus en tête), sinon `AllowTcpForwarding no` d'Alpine l'emporte.
FROM alpine:3.20
RUN apk add --no-cache openssh && ssh-keygen -A \
 && adduser -D -s /bin/sh meridian && echo 'meridian:meridian' | chpasswd \
 && mkdir -p /etc/ssh/sshd_config.d \
 && printf 'PasswordAuthentication yes\nAllowTcpForwarding yes\nPermitRootLogin no\n' > /etc/ssh/sshd_config.d/meridian.conf
COPY --chown=meridian:meridian --chmod=600 authorized_keys /home/meridian/.ssh/authorized_keys
RUN chmod 700 /home/meridian/.ssh && chown meridian:meridian /home/meridian/.ssh
EXPOSE 22
CMD ["/usr/sbin/sshd", "-D", "-e"]
