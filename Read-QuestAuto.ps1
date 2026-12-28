param([int]$VmProcessId, [int]$Samples = 1, [int]$IntervalMs = 500, [int]$DeviceIndex = -1, [switch]$Worker)
$ErrorActionPreference = 'Stop'
$vm = @(Get-Process MuMuVMMHeadless | Where-Object { !$VmProcessId -or $_.Id -eq $VmProcessId })
if ($DeviceIndex -ge 0) {
    $pattern = '--comment\s+"?MuMuPlayer[^\s"]*-' + $DeviceIndex + '"?(?:\s|$)'
    $vm = @($vm | Where-Object {
        $command = (Get-CimInstance Win32_Process -Filter "ProcessId = $($_.Id)").CommandLine
        $command -match $pattern
    })
}
if ($vm.Count -ne 1) { throw "Cannot identify one running MuMu VM for device $DeviceIndex" }
if (![Environment]::Is64BitProcess) { throw 'Use 64-bit PowerShell' }
if (!('QuestAutoReader' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Collections.Generic;
public class QuestAutoReader {
 [StructLayout(LayoutKind.Sequential)]
 struct Region {
 public long address, allocation;
 public uint protection, padding;
 public long size;
 public uint state, access, type, reserved;
 }
 [DllImport("kernel32.dll",SetLastError=true)] static extern IntPtr OpenProcess(int flags,bool inherit,int id);
 [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
 [DllImport("kernel32.dll")] static extern long VirtualQueryEx(IntPtr handle,long address,out Region region,int size);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool ReadProcessMemory(IntPtr handle,long address,byte[] bytes,int count,out long read);

 // Ghost Soul M 1.0.23, 1920x1080. Two related Unity UI objects.
 const int Spacing=0x2e0;
 static bool Match(byte[] data, int p, int kind) {
    if (BitConverter.ToUInt32(data,p)>1) return false;
    if (BitConverter.ToInt32(data,p+23)!=58 || BitConverter.ToInt32(data,p+27)!=58
        || BitConverter.ToInt32(data,p+31)!=69 || data[p+35]!=69
        || BitConverter.ToInt32(data,p+48)!=kind) return false;
    int index=BitConverter.ToInt32(data,p+4);
    // Closing the exchange resets the first object's scale from 0.95 to 1.
    // Confirm ON using the changing rotation of the second object in Read.
    if(data[p]==1) {
        // Destroyed field widgets keep their index and last rotation, but
        // lose the link to the renderer. Exclude them before pairing.
        if(BitConverter.ToInt64(data,p+40)==0) return false;
        float scale=BitConverter.ToSingle(data,p+52);
        return index>0 && index<65536 && (kind==2 || scale==0.95f || scale==1.0f);
    }
    if(index!=0 || BitConverter.ToInt64(data,p+40)!=0) return false;
    if(kind==1) return BitConverter.ToSingle(data,p+52)==1.0f;
    // Closing a shop can freeze the ring at any angle. Validate the unit
    // vector instead of requiring one particular angle from a previous run.
    float x=BitConverter.ToSingle(data,p+52), y=BitConverter.ToSingle(data,p+56);
    return !(x==1.0f && y==0.0f) && Math.Abs(x*x+y*y-1.0f)<0.0001f;
 }
 public class Pair {
    public long First,Second,Third;
    public override string ToString() { return String.Format("{0:X}/{1:X}",First,Second) + (Third==0 ? "" : String.Format("/{0:X}",Third)); }
 }
 // The initial idle control has no rotation until Auto has run once.
 static bool Initial(byte[] data, int p, int kind) {
    int width=kind==2 ? 59 : 58;
    int height=kind==2 ? 68 : 69;
    return BitConverter.ToInt64(data,p)==0 && BitConverter.ToInt64(data,p+8)==0
        && BitConverter.ToInt32(data,p+16)==0 && data[p+20]==0 && data[p+21]==0 && data[p+22]==0
        && BitConverter.ToInt32(data,p+23)==width && BitConverter.ToInt32(data,p+27)==width
        // Unused bytes between the last dimension and the pointer vary by session.
        && BitConverter.ToInt32(data,p+31)==height && data[p+35]==height
        && BitConverter.ToInt64(data,p+40)==0 && BitConverter.ToInt32(data,p+48)==kind
        && BitConverter.ToSingle(data,p+52)==1.0f && BitConverter.ToInt64(data,p+56)==0;
 }
 static bool Adjacent(long a,long b) {
    return ((a+Spacing)&4095)==(b&4095) && ((a&4095)+Spacing>=4096 || b==a+Spacing);
 }
 public static Pair Find(int id, bool allowInitial=true) {
    IntPtr h=OpenProcess(0x410,false,id);
    if(h==IntPtr.Zero) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
    try {
        long cursor=0;
        var initial=new List<long>[] {new List<long>(),new List<long>(),new List<long>()};
        var first=new List<long>();
        var second=new List<long>();
        Region r;
        const int block=4194304;
        
        byte[] data=new byte[block+64];
        while(VirtualQueryEx(h,cursor,out r,48)>0) {
            cursor=r.address+r.size;
            if(cursor<=r.address) break;
            if(r.state!=4096 || r.size<536870912 || (r.access & 257)!=0) continue;
            for(long a=r.address;a<cursor;a+=block) {
                int size=(int)Math.Min(data.Length,cursor-a);
                long got;
                if(!ReadProcessMemory(h,a,data,size,out got)) continue;
                for(int p=0;p+64<=size && p<block;p+=8) {
                    if(data[p+23]!=58 && data[p+23]!=59) continue;
                    int kind=data[p+48];
                    if(kind<3 && Initial(data,p,kind)) initial[kind].Add(a+p);
                    if(data[p+23]!=58 || data[p+27]!=58) continue;
                    if(Match(data,p,1)) first.Add(a+p);
                    if(Match(data,p,2)) second.Add(a+p);
                }
            }
        }
        // Guest pages can survive an app restart. Reject frozen ON records.
        Pair active=null, idle=null;
        bool frozen=false;
        int idleCount=0;
        foreach(long a in first) foreach(long b in second) {
            // Adjacent Android pages may live far apart in Windows RAM.
            if(!Adjacent(a,b)) continue;
            Pair pair=new Pair {First=a,Second=b};
            string state=Read(id,pair);
            if(state=="ON") {
                if(active!=null) return null;
                active=pair;
            } else if(state=="OFF") {
                idle=pair;
                idleCount++;
            } else frozen=true;
        }
        if(active!=null) return active;
        // A shop can temporarily hide the rotating object. Never switch to
        // a leftover startup record after observing a live pair.
        if(frozen) return null;
        if(idleCount!=0) return idleCount==1 ? idle : null;
        if(!allowInitial) return null;
        foreach(long a in initial[0]) foreach(long b in initial[1]) foreach(long c in initial[2]) {
            if(!Adjacent(a,b) || !Adjacent(b,c)) continue;
            Pair cold=new Pair {First=a,Second=b,Third=c};
            if(Read(id,cold)=="OFF") {idle=cold; idleCount++;}
        }
        return idleCount==1 ? idle : null;
    } finally { CloseHandle(h); }
 }
 static bool Fetch(IntPtr h,Pair pair,byte[] left,byte[] right) {
    long got;
    return ReadProcessMemory(h,pair.First,left,64,out got) && ReadProcessMemory(h,pair.Second,right,64,out got)
        && Match(left,0,1) && Match(right,0,2) && left[0]==right[0]
        && BitConverter.ToInt32(left,4)-BitConverter.ToInt32(right,4)==left[0];
 }
 public static string Read(int id,Pair pair) {
    if(pair==null) return "UNKNOWN";
    var h=OpenProcess(0x410,false,id);
    if(h==IntPtr.Zero) return "UNKNOWN";
    try {
        byte[] left=new byte[64],right=new byte[64];
        if(pair.Third!=0) {
            long got;
            byte[] last=new byte[64];
            if(ReadProcessMemory(h,pair.First,left,64,out got) && Initial(left,0,0)
                && ReadProcessMemory(h,pair.Second,right,64,out got) && Initial(right,0,1)
                && ReadProcessMemory(h,pair.Third,last,64,out got) && Initial(last,0,2)) return "OFF";
            return "UNKNOWN";
        }
        if(!Fetch(h,pair,left,right)) return "UNKNOWN";
        if(left[0]==0) return "OFF";
        int rotation=BitConverter.ToInt32(right,52);
        System.Threading.Thread.Sleep(180);
        if(Fetch(h,pair,left,right) && left[0]==1 && BitConverter.ToInt32(right,52)!=rotation) return "ON";
        return "UNKNOWN";
    } finally { CloseHandle(h); }
 }
}
'@
}
# Each MuMu instance runs in its own process. Queue only the expensive scan;
# cached reads must remain independent while another screen is starting.
function Find-QueuedAuto($vmId, $initial) {
    $gates = [System.Threading.WaitHandle[]]@(
        [System.Threading.Mutex]::new($false, 'Local\QuestRust.AutoScan')
        [System.Threading.Mutex]::new($false, 'Local\QuestRust.AutoScan.2')
    )
    $slot = [System.Threading.WaitHandle]::WaitTimeout
    try {
        try {
            $slot = [System.Threading.WaitHandle]::WaitAny($gates, 120000)
        } catch [System.Threading.AbandonedMutexException] {
            # WaitAny transfers ownership if a worker exits during a scan.
            $slot = $_.Exception.MutexIndex
        }
        if ($slot -lt 0 -or $slot -ge $gates.Length) { return $null }
        return [QuestAutoReader]::Find($vmId, $initial)
    } finally {
        if ($slot -ge 0 -and $slot -lt $gates.Length) {
            $gates[$slot].ReleaseMutex()
        }
        foreach ($gate in $gates) { $gate.Dispose() }
    }
}
$address = $null
if ($Worker) {
    $allowInitial = $true
    while ($null -ne ($request = [Console]::ReadLine())) {
        if ($vm[0].HasExited) { break }
        if ($request -eq 'RESET') {
            $address = $null
            continue
        }
        if ($request -ne 'READ') { break }
        $state = [QuestAutoReader]::Read($vm[0].Id,$address)
        if ($state -eq 'UNKNOWN') {
            $address = Find-QueuedAuto $vm[0].Id $allowInitial
            $state = [QuestAutoReader]::Read($vm[0].Id,$address)
        }
        if ($address -and !$address.Third) { $allowInitial = $false }
        [Console]::WriteLine($state)
    }
    return
}
$address = [QuestAutoReader]::Find($vm[0].Id)
for ($i=0; $i -lt $Samples; $i++) {
    if ($i) { Start-Sleep -Milliseconds $IntervalMs }
    $state = [QuestAutoReader]::Read($vm[0].Id,$address)
    if ($i -and $state -eq 'UNKNOWN') {
        $address = [QuestAutoReader]::Find($vm[0].Id)
        $state = [QuestAutoReader]::Read($vm[0].Id,$address)
    }
    [pscustomobject]@{ Time = Get-Date -Format 'HH:mm:ss.fff'; VM = $vm[0].Id; Address = [string]$address; Auto = $state }
}
