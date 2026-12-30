#!/system/bin/sh
# U 盘看门狗 v3（pandora / Skyward 0.6.1）
# 由 device.toml 的 [[service]] 启动，Skyward 自己的 system-init 会拉起并守着它。
#
# 被动模式（默认）：不抢端口、不动 adb/MTP，只做两件事
#   1) /mnt/usb 被挂成只读 → remount rw（备份写不进去的原因）
#   2) 盘拔了但挂载点还在 → umount -l（图形页 EBUSY 的原因）
# 主动模式（/skyward/root/usbwatch.active 存在时才自己挂盘，切 host 只在需要时做一次）
#
# 手动查看：sh /skyward/root/usbwatch.sh status

ROLE=/sys/class/usb_role/a600000.ssusb-role-switch/role

pickdir() {
    for d in /skyward/run /dev/doubao /tmp/doubao; do
        if mkdir -p "$d" 2>/dev/null; then
            if touch "$d/.w" 2>/dev/null; then rm -f "$d/.w"; echo "$d"; return 0; fi
        fi
    done
    echo /tmp
}

SD=$(pickdir)
MODE=$SD/usb-watch.mode
PID=$SD/usb-watch.pid
LOG=$SD/usb-watch.log

log() {
    echo "$(date '+%H:%M:%S' 2>/dev/null) $*" >> "$LOG" 2>/dev/null
}

if [ "$1" = status ]; then
    echo "状态目录 : $SD"
    echo "模式     : $(cat "$MODE" 2>/dev/null)"
    echo "pid      : $(cat "$PID" 2>/dev/null)"
    echo "OTG role : $(cat "$ROLE" 2>/dev/null)"
    echo "挂载行   : $(awk '$2 == "/mnt/usb" {print $1, $3, $4}' /proc/mounts 2>/dev/null | head -n 1)"
    echo "--- 日志尾部 ---"
    tail -n 12 "$LOG" 2>/dev/null
    exit 0
fi

# 已经在跑就别再起一份
for p in "$PID" /skyward/run/usb-watch.pid /dev/doubao/usb-watch.pid /tmp/usb-watch.pid; do
    [ -f "$p" ] || continue
    q=$(cat "$p" 2>/dev/null)
    [ -n "$q" ] || continue
    [ "$q" = "$$" ] && continue
    if [ -d "/proc/$q" ]; then exit 0; fi
done

echo $$ > "$PID" 2>/dev/null
echo $$ > /tmp/usb-watch.pid 2>/dev/null
echo passive > /tmp/usb-watch.mode 2>/dev/null
[ -f "$MODE" ] || echo passive > "$MODE" 2>/dev/null
echo "<6>doubao_usbwatch: start pid=$$ dir=$SD" > /dev/kmsg 2>/dev/null
log "--- 看门狗启动 pid=$$ 状态目录=$SD ---"

# 找真正挂在 USB 上的分区：光看 sdX1 不够，sda1/sdb1 是机器内部的 UFS，
# 主动模式下绡不能去挂它们。判据是 sysfs 的 device 链里带 usb。
is_usb() {
    t=$(readlink -f "/sys/class/block/$1/device" 2>/dev/null)
    case "$t" in
        *usb*) return 0 ;;
    esac
    return 1
}

first_usb_part() {
    for d in $(ls -1 /sys/class/block 2>/dev/null); do
        case "$d" in
            sd[a-z][0-9]*) ;;
            *) continue ;;
        esac
        if is_usb "$d"; then echo "$d"; return 0; fi
    done
    return 1
}

switch_host() {
    cur=$(cat "$ROLE" 2>/dev/null)
    [ "$cur" = host ] && return 0
    [ -e "$ROLE" ] || return 1
    ( echo host > "$ROLE" ) &
    i=0
    while [ "$i" -lt 5 ]; do
        sleep 1
        i=$((i+1))
        [ "$(cat "$ROLE" 2>/dev/null)" = host ] && { log "OTG 已切到 host"; return 0; }
    done
    kill %1 2>/dev/null
    log "OTG 切 host 未成功（role=$(cat "$ROLE" 2>/dev/null)）"
    return 1
}

last=""
last_err=""
while :; do
    sleep 2
    active=no
    [ -f /skyward/root/usbwatch.active ] && active=yes
    [ "$(cat "$MODE" 2>/dev/null)" = active ] && active=yes

    line=$(awk '$2 == "/mnt/usb" {print $1, $4}' /proc/mounts 2>/dev/null | head -n 1)
    if [ -n "$line" ]; then
        src=${line%% *}
        opts=${line##* }
        if [ ! -e "$src" ]; then
            umount -l /mnt/usb 2>/dev/null
            log "盘已拔出（$src 不在了），已卸载 /mnt/usb"
            last=""
            continue
        fi
        case ",$opts," in
            *,ro,*)
                if mount -o remount,rw /mnt/usb 2>/dev/null; then
                    log "$src 被挂成只读，已抢回 rw"
                else
                    log "$src 是只读，remount rw 没成功"
                fi ;;
        esac
        continue
    fi

    d=$(first_usb_part)
    if [ -z "$d" ]; then
        last=""
        continue
    fi

    if [ "$active" != yes ]; then
        if [ "$d" != "$last" ]; then
            log "U 盘在（/dev/block/$d）但没挂载；被动模式等 Skyward 挂它"
            last=$d
        fi
        continue
    fi

    if [ "$(cat "$ROLE" 2>/dev/null)" != host ]; then
        switch_host
    fi
    node="/dev/block/$d"
    if mount -o rw "$node" /mnt/usb 2>/tmp/usbw.err; then
        log "主动模式：插入 $node，已挂 /mnt/usb rw"
        last=$d
        continue
    fi
    if mount -t exfat -o rw,nosuid,nodev,noexec,fmask=0077,dmask=0077,iocharset=utf8 "$node" /mnt/usb 2>/tmp/usbw.err; then
        log "主动模式：插入 $node，已挂 /mnt/usb rw（exfat）"
        last=$d
        continue
    fi
    if mount -t vfat -o rw,nosuid,nodev,noexec,fmask=0077,dmask=0077,iocharset=utf8,utf8=1 "$node" /mnt/usb 2>/tmp/usbw.err; then
        log "主动模式：插入 $node，已挂 /mnt/usb rw（vfat）"
        last=$d
        continue
    fi
    err=$(head -n 1 /tmp/usbw.err 2>/dev/null)
    if [ "$err" != "$last_err" ]; then
        log "$node 挂不上：$err"
        last_err=$err
    fi
    last=$d
done
