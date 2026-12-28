package require Tk
wm title . {CropTemplate — MuMu / LDPlayer + ดูพิกัด/ขอบเขต}
set executable $::env(QUEST_RUST_EXE)
set root $::env(QUEST_RUST_ROOT)
set device {}
set status {กด 'ค้นหา MuMu/LD' แล้วเลือกเครื่องเพื่อดึงภาพจอจริง หรือโหลดรูปจากไฟล์}
set name template
set directory [file join $root templates]
set settings [file join $root crop_save_dir.txt]
if {[file exists $settings]} {if {![catch {set fh [open $settings r];fconfigure $fh -encoding utf-8;set old [string trim [read $fh]];close $fh}] && [file isdirectory $old]} {set directory $old}}
set mouse {เลื่อนเมาส์บนรูปเพื่อดูพิกัด (x, y)}
set center —
set zone —
set box —
set size {ยังไม่ได้ลากกรอบ}
set keys {}
set loaded 0
set selection {}
set clickpt {}
set scale 1.0
set zoom 1.0
set ox 0
set oy 0
set mode {}
set viewW 1000
set viewH 640
image create photo original
image create photo display
proc copy_value {var} {upvar #0 $var val;clipboard clear;clipboard append $val}
proc refresh {} {
    global executable keys device status
    set status {กำลังค้นหาเครื่อง MuMu/LDPlayer ...};update idletasks
    set keys {};set labels {}
    if {[catch {set fd [open [list | $executable --worker crop-list 2>@1] r];fconfigure $fd -encoding utf-8;set output [read $fd];close $fd} error]} {set status "หาเครื่องไม่ได้: $error";return}
    foreach row [split $output \n] {
        set fields [split [string trim $row] \t]
        if {[llength $fields] != 2} continue
        lappend keys [lindex $fields 0];lappend labels [lindex $fields 1]
    }
    .bar.devices configure -values $labels
    if {[llength $labels]} {.bar.devices current 0;set status "เจอ [llength $labels] เครื่อง — เลือกแล้วกด 'จับภาพจอจริง'"} else {set device {};set status {ไม่เจอเครื่อง MuMu/LDPlayer ที่พร้อมใช้}}
}
proc grab {} {
    global executable root keys status
    set idx [.bar.devices current]
    if {$idx<0} {tk_messageBox -icon warning -message {ยังไม่ได้เลือกเครื่อง};return}
    set status {กำลังจับภาพจริง ...};update idletasks
    set path [file join $root crop_capture.png]
    if {[catch {exec $executable --worker crop-grab [lindex $keys $idx] $path} error]} {tk_messageBox -icon error -message $error;return}
    load_image $path
}
proc open_image {} {
    set path [tk_getOpenFile -filetypes {{{Image files} {.png .jpg .jpeg .bmp .gif .ppm}} {{All files} *}}]
    if {$path ne {}} {load_image $path}
}
proc load_image {path} {
    global loaded selection clickpt status executable root
    set converted [file join $root crop_loaded.png]
    if {[catch {rust_crop_load $path $converted;original configure -file $converted} err]} {tk_messageBox -icon error -message {โหลดรูปไม่สำเร็จ};return}
    set loaded 1;set selection {};set clickpt {};reset_zoom;update_coords
    set status "ขนาดจริง [image width original]×[image height original] px — ลากกรอบ | Z/X ซูม | WASD เลื่อน"
}
proc clamp_pan {} {
    global viewW viewH scale ox oy
    set w [expr {[image width original]*$scale}];set h [expr {[image height original]*$scale}]
    set ox [expr {$w <= $viewW ? ($viewW-$w)/2 : min(0,max($viewW-$w,$ox))}]
    set oy [expr {$h <= $viewH ? ($viewH-$h)/2 : min(0,max($viewH-$h,$oy))}]
}
proc render {} {
    global loaded zoom scale ox oy viewW viewH root
    if {!$loaded} return
    set fit [expr {min(double($viewW)/[image width original],double($viewH)/[image height original],1.)}]
    set target [expr {$fit*$zoom}]
    set scale $target
    clamp_pan
    set x1 [expr {int(max(0,floor(-$ox/$scale)))}]
    set y1 [expr {int(max(0,floor(-$oy/$scale)))}]
    set x2 [expr {int(min([image width original],ceil(($viewW-$ox)/$scale)))}]
    set y2 [expr {int(min([image height original],ceil(($viewH-$oy)/$scale)))}]
    set w [expr {max(1,round(($x2-$x1)*$scale))}]
    set h [expr {max(1,round(($y2-$y1)*$scale))}]
    set file [file join $root crop_preview.png]
    rust_crop_preview $file $x1 $y1 $x2 $y2 $w $h
    display configure -file $file
    .canvas delete photo
    .canvas delete placeholder
    .canvas create image [expr {$ox+$x1*$scale}] [expr {$oy+$y1*$scale}] -image display -anchor nw -tags photo
    .canvas lower photo
    redraw
}
proc reset_zoom {} {
    global loaded zoom ox oy
    if {!$loaded} return
    set zoom 1.0;set ox 0;set oy 0;render
}
proc coords {x y} {
    global scale ox oy
    list [expr {max(0,min([image width original],($x-$ox)/$scale))}] [expr {max(0,min([image height original],($y-$oy)/$scale))}]
}
proc zoom_at {factor {x 500} {y 320}} {
    global loaded zoom scale ox oy viewW viewH
    if {!$loaded} return
    lassign [coords $x $y] ix iy
    set zoom [expr {max(1.0,min(8.0,$zoom*$factor))}]
    set fit [expr {min(double($viewW)/[image width original],double($viewH)/[image height original],1.)}]
    set next [expr {$fit*$zoom}]
    set ox [expr {$x-$ix*$next}];set oy [expr {$y-$iy*$next}];render
}
proc pan {dx dy} {
    global loaded ox oy
    if {!$loaded} return
    set ox [expr {$ox+$dx}];set oy [expr {$oy+$dy}];clamp_pan
    render
}
proc ordered {s} {lassign $s a b c d;list [expr {min($a,$c)}] [expr {min($b,$d)}] [expr {max($a,$c)}] [expr {max($b,$d)}]}
proc canvas_coords {x y} {global scale ox oy;list [expr {$x*$scale+$ox}] [expr {$y*$scale+$oy}]}
proc redraw {} {
    global selection clickpt
    .canvas delete selection
    if {[llength $selection]} {
        lassign [ordered $selection] a b c d;lassign [canvas_coords $a $b] x1 y1;lassign [canvas_coords $c $d] x2 y2
        .canvas create rectangle $x1 $y1 $x2 $y2 -outline #ffee33 -width 2 -tags selection
        set mx [expr {($x1+$x2)/2.}];set my [expr {($y1+$y2)/2.}]
        foreach p [list [list $x1 $y1] [list $mx $y1] [list $x2 $y1] [list $x1 $my] [list $x2 $my] [list $x1 $y2] [list $mx $y2] [list $x2 $y2]] {
            lassign $p x y;.canvas create rectangle [expr {$x-4}] [expr {$y-4}] [expr {$x+4}] [expr {$y+4}] -fill #ffee33 -outline black -tags selection
        }
    } elseif {[llength $clickpt]} {
        lassign [canvas_coords {*}$clickpt] x y
        .canvas create line [expr {$x-12}] $y [expr {$x+12}] $y -fill #00eebb -width 2 -tags selection
        .canvas create line $x [expr {$y-12}] $x [expr {$y+12}] -fill #00eebb -width 2 -tags selection
    }
}
proc update_coords {} {
    global selection clickpt center zone box size
    if {[llength $selection]} {
        lassign [ordered $selection] x1 y1 x2 y2
        foreach v {x1 y1 x2 y2} {set $v [expr {round([set $v])}]}
        set center "([expr {($x1+$x2)/2}], [expr {($y1+$y2)/2}])"
        set zone "($y1, $y2, $x1, $x2)"
        set box "($x1, $y1, $x2, $y2)"
        set size "ขนาด [expr {$x2-$x1}] × [expr {$y2-$y1}] px"
    } else {
        set zone —;set box —;set size {ยังไม่ได้ลากกรอบ};set center —
        if {[llength $clickpt]} {lassign $clickpt x y;set center "($x, $y)"}
    }
}
proc motion {x y} {
    global loaded mouse
    if {!$loaded} return
    lassign [coords $x $y] ix iy
    set mouse "([expr {int($ix)}], [expr {int($iy)}])"
    .canvas delete cross
    .canvas create line $x 0 $x 640 -fill #999999 -dash {3 4} -tags cross
    .canvas create line 0 $y 1000 $y -fill #999999 -dash {3 4} -tags cross
}
proc down {x y} {
    global loaded selection clickpt mode anchor old handle scale
    if {!$loaded} return
    set anchor [coords $x $y];set old $selection;set clickpt {};set mode new;set handle {}
    if {[llength $selection]} {
        lassign [ordered $selection] x1 y1 x2 y2
        lassign $anchor ix iy
        set limit [expr {10/$scale}]
        set mx [expr {($x1+$x2)/2.}];set my [expr {($y1+$y2)/2.}]
        foreach {h hx hy} [list nw $x1 $y1 n $mx $y1 ne $x2 $y1 w $x1 $my e $x2 $my sw $x1 $y2 s $mx $y2 se $x2 $y2] {
            if {abs($ix-$hx)<=$limit && abs($iy-$hy)<=$limit} {set mode resize;set handle $h;break}
        }
        if {$mode eq "new" && $ix>$x1 && $ix<$x2 && $iy>$y1 && $iy<$y2} {set mode move}
    }
    if {$mode eq "new"} {set selection [concat $anchor $anchor]}
    redraw
}
proc drag {x y} {
    global loaded selection mode anchor old handle
    if {!$loaded || $mode eq {}} return
    lassign [coords $x $y] ix iy
    lassign $anchor ax ay
    if {$mode eq "new"} {set selection [list $ax $ay $ix $iy]} else {
        lassign [ordered $old] x1 y1 x2 y2
        if {$mode eq "move"} {
            set dx [expr {max(-$x1,min([image width original]-$x2,$ix-$ax))}]
            set dy [expr {max(-$y1,min([image height original]-$y2,$iy-$ay))}]
            set selection [list [expr {$x1+$dx}] [expr {$y1+$dy}] [expr {$x2+$dx}] [expr {$y2+$dy}]]
        } else {
            if {[string first w $handle]>=0} {set x1 $ix}
            if {[string first e $handle]>=0} {set x2 $ix}
            if {[string first n $handle]>=0} {set y1 $iy}
            if {[string first s $handle]>=0} {set y2 $iy}
            set selection [list $x1 $y1 $x2 $y2]
        }
    }
    redraw;update_coords
}
proc up {x y} {
    global mode selection clickpt
    if {$mode eq {}} return
    drag $x $y
    lassign [ordered $selection] x1 y1 x2 y2
    if {$mode eq "new" && abs($x2-$x1)<3 && abs($y2-$y1)<3} {set clickpt [list [expr {int($x1)}] [expr {int($y1)}]];set selection {}}
    set mode {};redraw;update_coords
}
proc choose_dir {} {
    global directory settings
    set d [tk_chooseDirectory -initialdir $directory]
    if {$d ne {}} {set directory $d;set f [open $settings w];fconfigure $f -encoding utf-8;puts $f $d;close $f}
}
proc open_dir {} {global directory;catch {exec explorer.exe [file nativename $directory] &}}
proc save_crop {} {
    global selection name directory status
    if {![llength $selection]} {tk_messageBox -icon warning -message {ยังไม่ได้ลากกรอบ};return}
    lassign [ordered $selection] x1 y1 x2 y2
    foreach v {x1 y1 x2 y2} {set $v [expr {round([set $v])}]}
    if {$x2<=$x1||$y2<=$y1} return
    set base [string trim $name];if {$base eq {}} {set base template}
    set base [file rootname [file tail $base]]
    file mkdir $directory
    set target [file join $directory "${base}.png"];set n 2
    while {[file exists $target]} {set target [file join $directory "${base}_$n.png"];incr n}
    image create photo result
    result copy original -from $x1 $y1 $x2 $y2
    if {[catch {result write $target -format png} err]} {tk_messageBox -icon error -message $err} else {set status "เซฟแล้ว: $target"}
    image delete result
}
ttk::frame .bar -padding 6
pack .bar -fill x
ttk::label .bar.label -text {เครื่อง:}
ttk::combobox .bar.devices -textvariable device -width 38 -state readonly
pack .bar.label .bar.devices -side left -padx 2
set i 0
foreach {text action} {{ค้นหา MuMu/LD} refresh {📷 จับภาพจอจริง} grab {📂 โหลดจากไฟล์} open_image {＋ ซูม (Z)} {zoom_at 1.25} {－ ซูม (X)} {zoom_at 0.8} {รีเซ็ต (R)} reset_zoom} {
    ttk::button .bar.b$i -text $text -command $action;pack .bar.b$i -side left -padx 2;incr i
}
canvas .canvas -width 1000 -height 640 -bg #222222 -highlightthickness 0 -cursor tcross -takefocus 1
pack .canvas -padx 6 -pady 6
.canvas create text 500 320 -fill #aaaaaa -font {{Segoe UI} 14} -justify center -text "ยังไม่มีรูป\n\nกด ค้นหา MuMu/LD → 📷 จับภาพจอจริง ก่อน\n(หรือ 📂 โหลดจากไฟล์)\nแล้วค่อยลากกรอบเลือกส่วนที่จะตัด\n\nZ ซูมเข้า · X ซูมออก · WASD เลื่อนภาพ" -tags placeholder
bind .canvas <ButtonPress-1> {down %x %y}
bind .canvas <B1-Motion> {drag %x %y;motion %x %y}
bind .canvas <ButtonRelease-1> {up %x %y}
bind .canvas <Motion> {motion %x %y}
bind .canvas <Leave> {.canvas delete cross}
bind .canvas <Enter> {focus .canvas}
bind .canvas <MouseWheel> {zoom_at [expr {%D>0?1.25:0.8}] %x %y}
foreach {key cmd} {z {zoom_at 1.25} x {zoom_at 0.8} r reset_zoom w {pan 0 70} a {pan 70 0} s {pan 0 -70} d {pan -70 0}} {bind .canvas <Key-$key> $cmd;bind .canvas <Key-[string toupper $key]> $cmd}
ttk::frame .save -padding 6
pack .save -fill x
ttk::label .save.label -text {ชื่อไฟล์:}
ttk::entry .save.name -textvariable name -width 24
ttk::label .save.png -text .png
ttk::button .save.save -text {💾 เซฟกรอบที่เลือก} -command save_crop
ttk::label .save.hint -text {Z/X ซูม · WASD เลื่อน · R รีเซ็ต} -foreground #888888
pack .save.label .save.name .save.png .save.save -side left -padx 4
pack .save.hint -side right
ttk::frame .folder -padding {6 0 6 6}
pack .folder -fill x
ttk::label .folder.label -text {เซฟลงโฟลเดอร์:}
ttk::entry .folder.path -textvariable directory -state readonly
ttk::button .folder.choose -text {📁 เปลี่ยนโฟลเดอร์} -command choose_dir
ttk::button .folder.open -text {เปิดโฟลเดอร์} -command open_dir
pack .folder.label -side left
pack .folder.path -side left -fill x -expand 1 -padx 4
pack .folder.choose .folder.open -side left -padx 2
ttk::labelframe .info -text { 📍 พิกัด / ขอบเขต — คัดลอกไปวางในโค้ดได้เลย } -padding 8
pack .info -fill x -padx 6 -pady {0 4}
ttk::label .info.mouse -text {เมาส์ตอนนี้:}
ttk::label .info.mouseval -textvariable mouse -font {Consolas 14 bold} -foreground #00aa77
grid .info.mouse -row 0 -column 0 -sticky w
grid .info.mouseval -row 0 -column 1 -columnspan 3 -sticky w
ttk::separator .info.sep
grid .info.sep -row 1 -column 0 -columnspan 4 -sticky ew -pady 4
set i 2
foreach {label var hint} {{จุดกลาง (สำหรับ tap):} center {= พิกัดแตะปุ่ม เช่น BTN = (x, y)} {ZONE (y0, y1, x0, x1):} zone {= รูปแบบโซนของ detector ส่วนใหญ่} {REGION (x0, y0, x1, y1):} box {= รูปแบบ เช่น SKILL_ICON_REGION}} {
    ttk::label .info.label$i -text $label -width 22
    ttk::label .info.val$i -textvariable $var -font {Consolas 12} -width 24 -foreground #ee88bb
    ttk::button .info.copy$i -text {📋 คัดลอก} -width 10 -command [list copy_value $var]
    ttk::label .info.hint$i -text $hint -foreground #888888
    grid .info.label$i .info.val$i .info.copy$i .info.hint$i -row $i -sticky w -padx 3 -pady 1
    incr i
}
ttk::label .info.size -textvariable size -foreground #888888
grid .info.size -row 5 -column 0 -columnspan 4 -sticky w
ttk::label .status -textvariable status -foreground #00aa77
pack .status -fill x -padx 8 -pady {0 6}
if {[file exists [file join $root crop_icon.ico]]} {catch {wm iconbitmap . [file join $root crop_icon.ico]}}
if {[info exists ::env(QUEST_GUI_SELFTEST)]} {
    if {[info exists ::env(QUEST_CROP_SAMPLE)]} {
        load_image $::env(QUEST_CROP_SAMPLE)
        set selection {20 30 200 150};redraw;update_coords
        zoom_at 1.25;pan 10 10
    }
    puts "Crop GUI OK";destroy .
} else {after 50 refresh;tkwait window .}
