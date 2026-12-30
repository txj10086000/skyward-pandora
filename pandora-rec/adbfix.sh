#!/system/bin/sh
# UDC 兜底（pandora / Skyward 0.6.1）
# init.recovery.qcom.rc 靠 ro.boot.usbcontroller 设 sys.usb.controller；
# 该属性为空时（某些启动路径），init.rc 里 write .../UDC "" 会失败，adb 就完全不出现。
# 这里在 UI 设置 sys.usb.config 之前补上：没有值就取 /sys/class/udc 里唯一的那个。

c=$(getprop sys.usb.controller 2>/dev/null)
if [ -n "$c" ]; then
    echo "<6>doubao_adbfix: sys.usb.controller 已是 $c" > /dev/kmsg 2>/dev/null
    exit 0
fi

u=""
for d in $(ls -1 /sys/class/udc 2>/dev/null); do
    if [ -n "$u" ]; then
        echo "<6>doubao_adbfix: /sys/class/udc 有多个（$u / $d），不猜" > /dev/kmsg 2>/dev/null
        exit 0
    fi
    u=$d
done

if [ -z "$u" ]; then
    echo "<6>doubao_adbfix: /sys/class/udc 是空的，没法补" > /dev/kmsg 2>/dev/null
    exit 0
fi

setprop sys.usb.controller "$u"
echo "<6>doubao_adbfix: sys.usb.controller 补成 $u" > /dev/kmsg 2>/dev/null
exit 0
