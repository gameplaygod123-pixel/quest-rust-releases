package require Tk
wm title . {ToySellBot — สั่งงานบอทขายผนึกวิญญาณ}
wm geometry . 820x600
set root $::env(QUEST_RUST_ROOT)
set executable $::env(QUEST_RUST_EXE)
set child {}
set status พร้อม
set buttons {}
set battle_stop_file {}
set log_max_lines 5000
set log_max_chars 1000000
proc append_log {chunk} {
    global log_max_lines log_max_chars
    if {$chunk eq {}} return
    if {[string length $chunk] > $log_max_chars} {
        set chunk [string range $chunk end-[expr {$log_max_chars-1}] end]
    }
    .output.text configure -state normal
    .output.text insert end $chunk
    # Keep a bounded history in the widget even during multi-day runs.
    scan [.output.text index end-1c] "%d.%d" lastLine lastColumn
    set excess [expr {$lastLine - $log_max_lines - ($lastColumn == 0 ? 1 : 0)}]
    if {$excess > 0} {
        .output.text delete 1.0 "[expr {$excess+1}].0"
    }
    set chars [.output.text count -chars 1.0 end-1c]
    if {$chars ne {} && $chars > $log_max_chars} {
        .output.text delete 1.0 "1.0 + [expr {$chars-$log_max_chars}] chars"
    }
    .output.text see end
    .output.text configure -state disabled
}
proc clear_log {} {
    .output.text configure -state normal
    .output.text delete 1.0 end
    .output.text configure -state disabled
}
proc finished {} {
    global buttons status child battle_stop_file
    if {$battle_stop_file ne {}} {catch {file delete $battle_stop_file}; set battle_stop_file {}}
    set status พร้อม
    set child {}
    foreach b $buttons {$b configure -state normal}
    .controls.stop configure -state disabled
}
proc resume_worker {channel} {
    global child
    if {$child eq $channel} {read_worker}
}
proc read_worker {} {
    global child
    if {$child eq {}} return
    fileevent $child readable {}
    set chunk {}
    set lines 0
    set deadline [expr {[clock milliseconds] + 15}]
    # Limit each readable event so that continuous output cannot occupy the Tk event loop.
    while {$lines < 256 && [string length $chunk] < 65536 && [clock milliseconds] < $deadline} {
        if {[gets $child line] < 0} break
        if {[string length $line] > 8192} {
            set line "[string range $line 0 8191] …"
        }
        append chunk $line "\n"
        incr lines
    }
    append_log $chunk
    if {[eof $child]} {
        fconfigure $child -blocking 1
        set code 0
        if {[catch {close $child} error options]} {
            set code 1
            if {[dict exists $options -errorcode] && [lindex [dict get $options -errorcode] 0] eq "CHILDSTATUS"} {
                set code [lindex [dict get $options -errorcode] 2]
            }
        }
        append_log "\n===== จบ (exit $code) =====\n"
        finished
    } elseif {$lines >= 256 || [string length $chunk] >= 65536 || [clock milliseconds] >= $deadline} {
        # Yield to input and redraw events before draining another batch.
        after 10 [list resume_worker $child]
    } else {
        fileevent $child readable read_worker
    }
}
proc run {label args} {
    global child executable status buttons root battle_stop_file
    if {$child ne {}} {append_log "\n\[!\] มีงานกำลังทำงานอยู่ — กด 'หยุด' ก่อน\n";return}
    clear_log
    append_log "===== $label =====\n"
    if {[lindex $args 0] in {battle gold}} {
        set battle_stop_file [file join $root "[lindex $args 0]-stop-[pid]-[clock milliseconds].flag"]
        lappend args --stop-file $battle_stop_file
    }
    set command [list | $executable --worker {*}$args 2>@1]
    if {[catch {set child [open $command r]} err]} {append_log "\n\[ผิดพลาด\] $err\n";finished;return}
    fconfigure $child -encoding utf-8 -translation auto -blocking 0 -buffering line
    fileevent $child readable read_worker
    set status {กำลังทำงาน...}
    foreach b $buttons {$b configure -state disabled}
    .controls.stop configure -state normal
}
proc stop {} {
    global child battle_stop_file
    if {$child eq {}} return
    if {$battle_stop_file ne {}} {
        if {[catch {set f [open $battle_stop_file w]; close $f} error]} {append_log "\n$error\n"}
        append_log "\n\[กำลังหยุดและปล่อยจอย\]\n"
        return
    }
    foreach p [pid $child] {catch {exec taskkill.exe /PID $p /T /F}}
    append_log "\n\[หยุดโดยผู้ใช้\]\n"
}
proc close_window {} {
    global child battle_stop_file
    stop
    if {$battle_stop_file ne {}} {
        set deadline [expr {[clock milliseconds] + 4000}]
        while {$child ne {} && [clock milliseconds] < $deadline} {update;after 20}
    }
    destroy .
}
ttk::label .top -text {เปิดหน้า "ตลาดซื้อขาย → ขาย → หมวดผนึก(ดาบ)" ในเกมก่อน แล้วกดปุ่ม} -foreground #00aa77 -font {{Segoe UI} 10}
pack .top -fill x -padx 10 -pady {8 4}
ttk::frame .bar -padding 6
pack .bar -fill x
set actions {
    {{▶  ขายทุกเครื่อง พร้อมกัน} sell --parallel}
    {{🗑️ ขายขยะในกระเป๋า} junk}
    {{🗺️ เดินเควสซ้ายจอ ไม่วาร์ป} quest --left-tracker}
    {{🗺️ เควสจากเมนู ไม่วาร์ป} quest}
    {{⚡ เดินเควสแบบวาร์ป} quest --warp}
    {{⚡ กดเควสซ้ายจอแบบวาร์ป} quest --warp-left-tracker}
    {{🔄 เปลี่ยนโซน} zone}
    {{🪙 สรุปเงิน (ทองทุกจอ)} money}
    {{💰 ดูราคาที่ตั้งไว้} config}
    {{📱 เช็คเครื่อง MuMu} quest --list}
    {{⚔️ สงครามตะลุมบอน} battle}
    {{💰 ฟาร์มดันทอง} gold}
}
set i 0
foreach action $actions {
    set b .bar.b$i
    ttk::button $b -text [lindex $action 0] -width 26 -command [list run {*}$action]
    grid $b -row [expr {$i/2}] -column [expr {$i%2}] -padx 4 -pady 3 -sticky ew
    lappend buttons $b
    incr i
}
grid columnconfigure .bar {0 1} -weight 1
ttk::frame .controls -padding {6 0}
pack .controls -fill x
ttk::button .controls.stop -text {■ หยุด} -width 12 -command stop -state disabled
ttk::button .controls.clear -text {🧹 ล้างจอ} -width 12 -command clear_log
ttk::label .controls.status -textvariable status -foreground #888888
pack .controls.stop .controls.clear -side left -padx 4
pack .controls.status -side left -padx 10
frame .output
text .output.text -wrap word -font {{Segoe UI} 11} -background #1e1e1e -foreground #e6e6e6 -insertbackground #e6e6e6 -state disabled -yscrollcommand {.output.scroll set}
scrollbar .output.scroll -command {.output.text yview}
pack .output.scroll -side right -fill y
pack .output.text -side left -fill both -expand 1
pack .output -fill both -expand 1 -padx 10 -pady 8
wm protocol . WM_DELETE_WINDOW close_window
if {[info exists ::env(QUEST_GUI_SELFTEST)]} {
    if {[llength $buttons]!=12} {error "GUI action count"}
    .bar.b8 invoke
    set deadline [expr {[clock milliseconds]+10000}]
    while {$child ne {} && [clock milliseconds]<$deadline} {update;after 20}
    if {$child ne {} || [string first {พร้อมขาย} [.output.text get 1.0 end]]<0} {stop;error "GUI worker did not return config"}
    if {[info exists ::env(QUEST_GUI_LOG_TEST_FILE)]} {
        clear_log
        set child [open $::env(QUEST_GUI_LOG_TEST_FILE) r]
        fconfigure $child -encoding utf-8 -translation auto -blocking 0
        fileevent $child readable read_worker
        set deadline [expr {[clock milliseconds]+60000}]
        while {$child ne {} && [clock milliseconds]<$deadline} {update;after 10}
        if {$child ne {}} {close $child;error "log drain timed out"}
        set history [.output.text get 1.0 end-1c]
        scan [.output.text index end-1c] "%d.%d" lastLine lastColumn
        set retainedLines [expr {$lastLine - ($lastColumn == 0 ? 1 : 0)}]
        if {$retainedLines > $log_max_lines || [string length $history] > $log_max_chars ||
            [string first LOG_FIRST $history] >= 0 || [string first LOG_LAST $history] < 0} {
            error "GUI log retention check failed"
        }
        puts "GUI log stress check OK: $retainedLines lines, [string length $history] chars"
        clear_log
        if {[.output.text get 1.0 end-1c] ne {}} {error "clear log did not reset history"}
    }
    puts "GUI OK";destroy .
} else {tkwait window .}
