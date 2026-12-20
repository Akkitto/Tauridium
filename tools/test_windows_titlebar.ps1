param([Parameter(Mandatory = $true)][string]$Binary, [string]$Output = "release/evidence/windows-titlebar", [switch]$CaptureCaptionPreview)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'windows_fixture_server.ps1')
. (Join-Path $PSScriptRoot 'windows_download_reveal.ps1')
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'This GUI gate requires a fresh GitHub-hosted Windows CI user profile.' }
$Binary = (Resolve-Path -LiteralPath $Binary).Path
$AppConfig = Get-Content -LiteralPath (Join-Path $PSScriptRoot '../src-tauri/tauri.conf.json') -Raw | ConvertFrom-Json
$ProfileRoot = Join-Path ([Environment]::GetFolderPath('ApplicationData')) $AppConfig.identifier
if (Test-Path -LiteralPath $ProfileRoot) { throw 'Existing Tauridium data found; refusing to inspect or change it.' }
if (Get-Process -Name tauridium -ErrorAction SilentlyContinue) { throw 'An existing Tauridium process is running.' }
$Output = [IO.Path]::GetFullPath($Output)
[IO.Directory]::CreateDirectory($Output) | Out-Null
[IO.Directory]::CreateDirectory($ProfileRoot) | Out-Null
$Settings = Join-Path $ProfileRoot 'app_settings.json'
$Utf8 = New-Object Text.UTF8Encoding($false)
# Missing unifiedTitleBar exercises migration from an older profile.
[IO.File]::WriteAllText($Settings, '{"closeToSystemTray":false,"theme":"dark"}', $Utf8)
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class ChromeNative {
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
  [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
  [StructLayout(LayoutKind.Sequential)] public struct TitleInfo {
    public int Size; public Rect Bar;
    [MarshalAs(UnmanagedType.ByValArray, SizeConst=6)] public uint[] State;
    [MarshalAs(UnmanagedType.ByValArray, SizeConst=6)] public Rect[] Buttons;
  }
  [DllImport("user32.dll")] public static extern IntPtr GetMenu(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out Rect r);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll", SetLastError=true)] private static extern bool SetWindowPos(IntPtr h,IntPtr after,int x,int y,int width,int height,uint flags);
  [DllImport("user32.dll")] private static extern IntPtr GetAncestor(IntPtr h,uint flags);
  [DllImport("kernel32.dll")] private static extern uint GetCurrentThreadId();
  [DllImport("user32.dll")] private static extern IntPtr GetThreadDesktop(uint thread);
  [DllImport("user32.dll", SetLastError=true)] private static extern IntPtr OpenInputDesktop(uint flags,bool inherit,uint access);
  [DllImport("user32.dll")] private static extern bool CloseDesktop(IntPtr desktop);
  [DllImport("user32.dll", CharSet=CharSet.Unicode,SetLastError=true)] private static extern bool GetUserObjectInformation(IntPtr h,int index,System.Text.StringBuilder name,uint length,out uint needed);
  private static uint LastInputCount; private static int LastInputError;
  private static string DesktopName(IntPtr h) {
    if (h==IntPtr.Zero) return "unavailable";
    uint needed; var name=new System.Text.StringBuilder(160);
    return GetUserObjectInformation(h,2,name,320,out needed)?name.ToString():"unavailable";
  }
  public static string DesktopMetadata() {
    IntPtr input=OpenInputDesktop(0,false,1); int error=Marshal.GetLastWin32Error();
    try { return String.Format("session={0}; pointerBytes={1}; threadDesktop={2}; inputDesktop={3}; openError={4}; lastInputCount={5}; lastInputError={6}",System.Diagnostics.Process.GetCurrentProcess().SessionId,IntPtr.Size,DesktopName(GetThreadDesktop(GetCurrentThreadId())),DesktopName(input),input==IntPtr.Zero?error:0,LastInputCount,LastInputError); }
    finally { if (input!=IntPtr.Zero) CloseDesktop(input); }
  }
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetClassName(IntPtr h,System.Text.StringBuilder name,int length);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr h,System.Text.StringBuilder text,int length);
  [DllImport("user32.dll")] private static extern bool ShowWindowAsync(IntPtr h,int command);
  public static void MinimizeHostedOverlay(IntPtr window,int owner) {
    const int forceMinimize=11;
    // Minimize the identified runner window even if its UI thread is hung.
    if (GetForegroundWindow()==window && ProcessId(window)==owner) ShowWindowAsync(window,forceMinimize);
  }
  public static bool HostedOverlayCleared(IntPtr window,int owner) {
    return GetForegroundWindow()!=window || ProcessId(window)!=owner || !IsWindowVisible(window) || IsIconic(window);
  }
  private static readonly string WslPromptTitle=System.IO.Path.Combine(Environment.SystemDirectory,"wsl.exe");
  private static int WslPromptMinimizeRequests, OnboardingDismissals;
  public static int WslPromptRequests {
    get { return System.Threading.Volatile.Read(ref WslPromptMinimizeRequests); }
  }
  public static int OnboardingRequests {
    get { return System.Threading.Volatile.Read(ref OnboardingDismissals); }
  }
  public static bool IsHostedWslPrompt(string windowClass,string title) {
    return windowClass=="CASCADIA_HOSTING_WINDOW_CLASS"
      && (String.Equals(title,WslPromptTitle,StringComparison.OrdinalIgnoreCase)
       || String.Equals(title,"Administrator: "+WslPromptTitle,StringComparison.OrdinalIgnoreCase));
  }
  public static IDisposable GuardHostedDesktopPrompts() {
    // A GitHub-hosted ARM64 runner can open first-sign-in onboarding and
    // WSL update prompts during GUI tests. See runner-images #14069 and #14264.
    int session;
    using (var current=System.Diagnostics.Process.GetCurrentProcess()) session=current.SessionId;
    return new System.Threading.Timer(delegate {
      IntPtr window=GetForegroundWindow();
      if (window==IntPtr.Zero) return;
      var name=new System.Text.StringBuilder(128);
      GetClassName(window,name,name.Capacity);
      string windowClass=name.ToString();
      if (windowClass=="Windows.UI.Core.CoreWindow") {
        int owner=ProcessId(window);
        try {
          using (var process=System.Diagnostics.Process.GetProcessById(owner)) {
            // The minimized onboarding CoreWindow can still own the foreground.
            // Close only its verified process in this disposable runner session.
            if (process.ProcessName=="WWAHost" && process.SessionId==session
                && GetForegroundWindow()==window && ProcessId(window)==owner) {
              process.Kill();
              System.Threading.Interlocked.Increment(ref OnboardingDismissals);
            }
          }
        } catch (ArgumentException) { }
        catch (System.ComponentModel.Win32Exception) { }
        catch (InvalidOperationException) { }
        return;
      }
      if (windowClass!="CASCADIA_HOSTING_WINDOW_CLASS" || IsIconic(window)) return;
      var title=new System.Text.StringBuilder(512);
      GetWindowText(window,title,title.Capacity);
      if (IsHostedWslPrompt(name.ToString(),title.ToString()) && GetForegroundWindow()==window
          && ShowWindowAsync(window,6)) {
        System.Threading.Interlocked.Increment(ref WslPromptMinimizeRequests);
      }
    },null,0,50);
  }
  [StructLayout(LayoutKind.Sequential)] private struct MouseInput {
    public int X,Y; public uint Data,Flags,Time; public UIntPtr Extra;
  }
  [StructLayout(LayoutKind.Sequential)] private struct KeyboardInput {
    public ushort Key,Scan; public uint Flags,Time; public UIntPtr Extra;
  }
  [StructLayout(LayoutKind.Explicit)] private struct InputData {
    [FieldOffset(0)] public MouseInput Mouse;
    [FieldOffset(0)] public KeyboardInput Keyboard;
  }
  [StructLayout(LayoutKind.Sequential)] private struct Input { public uint Type; public InputData Data; }
  [DllImport("user32.dll", SetLastError=true)] private static extern uint SendInput(uint count,Input[] input,int size);
  public static bool Activate(IntPtr h) {
    if (GetForegroundWindow()==h) return true;
    SetForegroundWindow(h);
    if (GetForegroundWindow()==h) return true;
    // Simulate clicking the test window's empty drag area. Briefly raising
    // only our own window avoids clicking a shell popup that covers it.
    Rect rect=Title(h).Buttons[2];
    if (rect.Right<=rect.Left || rect.Bottom<=rect.Top) return false;
    Point point=new Point(); point.X=rect.Left-(int)Math.Ceiling(24.0*GetDpiForWindow(h)/96.0); point.Y=(rect.Top+rect.Bottom)/2;
    bool topmost=(WindowStyle(h,-20).ToInt64() & 8)!=0;
    if (!topmost && !SetWindowPos(h,new IntPtr(-1),0,0,0,0,0x213)) return false;
    try {
      if (GetAncestor(WindowFromPoint(point),2)!=h || !SetCursorPos(point.X,point.Y)) return false;
      Input down=new Input(), up=new Input(); down.Data.Mouse.Flags=2; up.Data.Mouse.Flags=4;
      LastInputCount=SendInput(2,new Input[]{down,up},Marshal.SizeOf(typeof(Input)));
      LastInputError=Marshal.GetLastWin32Error();
      if (LastInputCount!=2) return false;
      DateTime deadline=DateTime.UtcNow.AddSeconds(1);
      do { SetForegroundWindow(h); if (GetForegroundWindow()==h) return true; System.Threading.Thread.Sleep(10); } while (DateTime.UtcNow<deadline);
      return false;
    } finally {
      if (!topmost && !SetWindowPos(h,new IntPtr(-2),0,0,0,0,0x213)) throw new InvalidOperationException("Unable to restore the test window's normal Z order.");
    }
  }
  public static string WindowMetadata(IntPtr h) {
    uint pid; uint thread=GetWindowThreadProcessId(h,out pid);
    var name=new System.Text.StringBuilder(128); GetClassName(h,name,name.Capacity);
    string process="unavailable";
    try { process=System.Diagnostics.Process.GetProcessById((int)pid).ProcessName; }
    catch (ArgumentException) { }
    catch (System.ComponentModel.Win32Exception) { }
    return String.Format("HWND={0}; PID={1}; process={2}; thread={3}; class={4}; style=0x{5:x}",h,pid,process,thread,name,WindowStyle(h,-16).ToInt64());
  }
  public static bool HasCaptionStyles(IntPtr h) {
    const long required=0x00c00000|0x00080000|0x00040000|0x00020000|0x00010000;
    return (WindowStyle(h,-16).ToInt64() & required)==required;
  }
  public static void ClickCaption(IntPtr h,int index) {
    if (GetForegroundWindow()!=h) throw new InvalidOperationException("Refusing to click a background window.");
    Rect r=Title(h).Buttons[index];
    if (r.Right<=r.Left || r.Bottom<=r.Top) throw new InvalidOperationException("Caption button has no rectangle.");
    Point p=new Point(); p.X=(r.Left+r.Right)/2; p.Y=(r.Top+r.Bottom)/2;
    if (WindowFromPoint(p)!=h || !SetCursorPos(p.X,p.Y)) throw new InvalidOperationException("Caption button is covered.");
    if (GetForegroundWindow()!=h) throw new InvalidOperationException("Foreground changed before native click.");
    Input down=new Input(), up=new Input(); down.Data.Mouse.Flags=2; up.Data.Mouse.Flags=4;
    Input[] input={down,up};
    if (SendInput(2,input,Marshal.SizeOf(typeof(Input)))!=2) throw new InvalidOperationException("Native mouse click was blocked.");
  }
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h,int n);
  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(Point p);
  [DllImport("user32.dll")] private static extern bool SetCursorPos(int x,int y);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern IntPtr FindWindowEx(IntPtr p,IntPtr a,string c,string n);
  [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
  public static int ProcessId(IntPtr h) { uint pid; GetWindowThreadProcessId(h,out pid); return (int)pid; }
  [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] private static extern IntPtr GetWindow(IntPtr h,uint command);
  [DllImport("user32.dll", EntryPoint="GetWindowLongPtrW")] private static extern IntPtr WindowStyle(IntPtr h,int index);
  public static IntPtr MainWindow(int pid) {
    // Process.MainWindowHandle can choose WebView2's visible 16x16 helper.
    // Select the largest visible, unowned, captioned window of this process.
    IntPtr h=IntPtr.Zero, best=IntPtr.Zero; long largest=0;
    while ((h=FindWindowEx(IntPtr.Zero,h,null,null)) != IntPtr.Zero) {
      uint owner; GetWindowThreadProcessId(h,out owner);
      if (owner!=(uint)pid || !IsWindowVisible(h) || GetWindow(h,4)!=IntPtr.Zero
          || (WindowStyle(h,-16).ToInt64() & 0x00c00000)!=0x00c00000) continue;
      Rect r;
      if (GetWindowRect(h,out r)) {
        long width=(long)r.Right-r.Left, height=(long)r.Bottom-r.Top;
        if (width>64 && height>64 && width*height>largest) { best=h; largest=width*height; }
      }
    }
    return best;
  }
  [DllImport("user32.dll", EntryPoint="SendMessageW")] public static extern IntPtr SendMessage(IntPtr h,uint m,IntPtr w,IntPtr l);
  [DllImport("user32.dll", EntryPoint="SendMessageW")] private static extern IntPtr TitleMessage(IntPtr h,uint m,IntPtr w,ref TitleInfo info);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h,uint m,IntPtr w,IntPtr l);
  public static TitleInfo Title(IntPtr h) {
    TitleInfo t=new TitleInfo(); t.Size=Marshal.SizeOf(typeof(TitleInfo)); t.State=new uint[6]; t.Buttons=new Rect[6];
    TitleMessage(h,0x033f,IntPtr.Zero,ref t); return t;
  }
  public static int Hit(IntPtr h,Point p) {
    if (!SetCursorPos(p.X,p.Y)) return int.MinValue;
    return (int)SendMessage(h,0x84,IntPtr.Zero,new IntPtr(((p.Y&65535)<<16)|(p.X&65535)));
  }
  public static bool CaptionReady(IntPtr h,bool unified) {
    TitleInfo info=Title(h); int[] indexes={2,3,5}, hits={8,9,20};
    for (int i=0;i<indexes.Length;i++) {
      Rect r=info.Buttons[indexes[i]];
      if (r.Right<=r.Left || r.Bottom<=r.Top) return false;
      Point p=new Point(); p.X=(r.Left+r.Right)/2; p.Y=(r.Top+r.Bottom)/2;
      if ((info.State[indexes[i]] & 0x8001)!=0 || WindowFromPoint(p)!=h) return false;
      if (unified && Hit(h,p)!=hits[i]) return false;
    }
    return true;
  }
  public static bool TopResizeTarget(IntPtr h) {
    Rect outer; if (!GetWindowRect(h,out outer)) return false;
    Point point=new Point(); point.X=Title(h).Buttons[2].Left-24; point.Y=outer.Top+1;
    return WindowFromPoint(point)==h && Hit(h,point)==12;
  }
  public static bool OwnsPoint(IntPtr owner,Point point) { return GetAncestor(WindowFromPoint(point),2)==owner; }
  public static void SettingsShortcut(IntPtr owner) {
    if (GetForegroundWindow()!=owner) throw new InvalidOperationException("Refusing to type into a background test window.");
    // One ordered native chord avoids SendKeys punctuation translation and
    // cross-window timing differences, including with the classic menu bar.
    Input controlDown=new Input(), commaDown=new Input(), commaUp=new Input(), controlUp=new Input();
    controlDown.Type=commaDown.Type=commaUp.Type=controlUp.Type=1;
    controlDown.Data.Keyboard.Key=controlUp.Data.Keyboard.Key=0x11;
    commaDown.Data.Keyboard.Key=commaUp.Data.Keyboard.Key=0xbc;
    commaUp.Data.Keyboard.Flags=controlUp.Data.Keyboard.Flags=2;
    // This fresh-host fixture is the sole input owner. Clear its modifier
    // state left by earlier SendKeys calls before pressing the exact chord.
    Input shiftUp=new Input(), altUp=new Input(); shiftUp.Type=altUp.Type=1;
    shiftUp.Data.Keyboard.Key=0x10; altUp.Data.Keyboard.Key=0x12;
    shiftUp.Data.Keyboard.Flags=altUp.Data.Keyboard.Flags=2;
    Input[] chord={shiftUp,altUp,controlUp,controlDown,commaDown,commaUp,controlUp};
    LastInputCount=SendInput(7,chord,Marshal.SizeOf(typeof(Input)));
    LastInputError=Marshal.GetLastWin32Error();
    if (LastInputCount!=7) {
      // Release only keys this fixture attempted to inject before failing.
      SendInput(4,new Input[]{commaUp,controlUp,shiftUp,altUp},Marshal.SizeOf(typeof(Input)));
      throw new InvalidOperationException("Native Settings shortcut input was blocked.");
    }
  }
  private static Input KeyInput(ushort key,ushort scan,uint flags) {
    Input input=new Input(); input.Type=1;
    input.Data.Keyboard.Key=key;
    input.Data.Keyboard.Scan=scan;
    input.Data.Keyboard.Flags=flags;
    return input;
  }
  public static void ToggleSettingsCheckbox(IntPtr owner) {
    if (GetForegroundWindow()!=owner) throw new InvalidOperationException("Refusing to type into a background test window.");
    const uint keyUp=2;
    Input spaceUp=KeyInput(0x20,0,keyUp);
    Input[] input={KeyInput(0x10,0,keyUp),KeyInput(0x12,0,keyUp),KeyInput(0x11,0,keyUp),KeyInput(0x20,0,0),spaceUp};
    LastInputCount=SendInput((uint)input.Length,input,Marshal.SizeOf(typeof(Input)));
    LastInputError=Marshal.GetLastWin32Error();
    if (LastInputCount!=(uint)input.Length) {
      SendInput(1,new Input[]{spaceUp},Marshal.SizeOf(typeof(Input)));
      throw new InvalidOperationException("Native checkbox Space input was blocked.");
    }
  }
  public static void SettingsSearchText(IntPtr owner,string value) {
    if (GetForegroundWindow()!=owner) throw new InvalidOperationException("Refusing to type into a background test window.");
    const uint keyUp=2, unicode=4;
    Input controlUp=KeyInput(0x11,0,keyUp), aUp=KeyInput(0x41,0,keyUp);
    // The test owns input on the fresh runner. Clear modifiers, select the
    // existing query, and type through Windows in one ordered input batch.
    var input=new System.Collections.Generic.List<Input> {
      KeyInput(0x10,0,keyUp), KeyInput(0x12,0,keyUp), controlUp,
      KeyInput(0x11,0,0), KeyInput(0x41,0,0), aUp, controlUp
    };
    foreach (char character in value) {
      input.Add(KeyInput(0,(ushort)character,unicode));
      input.Add(KeyInput(0,(ushort)character,unicode|keyUp));
    }
    LastInputCount=SendInput((uint)input.Count,input.ToArray(),Marshal.SizeOf(typeof(Input)));
    LastInputError=Marshal.GetLastWin32Error();
    if (LastInputCount!=(uint)input.Count) {
      SendInput(2,new Input[]{aUp,controlUp},Marshal.SizeOf(typeof(Input)));
      throw new InvalidOperationException("Native Settings search text input was blocked.");
    }
  }
  public static void ClickPoint(IntPtr owner,int x,int y,bool right) {
    ClickPoint(owner,IntPtr.Zero,x,y,right);
  }
  private static bool OwnsInputPoint(IntPtr owner,IntPtr popup,Point p) {
    return popup==IntPtr.Zero ? OwnsPoint(owner,p) : WindowFromPoint(p)==popup;
  }
  private static void ClickPoint(IntPtr owner,IntPtr popup,int x,int y,bool right) {
    Point p=new Point(); p.X=x; p.Y=y;
    if (!OwnsInputPoint(owner,popup,p)) throw new InvalidOperationException("Refusing to click outside the test window.");
    if (GetForegroundWindow()!=owner) throw new InvalidOperationException("Refusing to click a background test window.");
    if (!SetCursorPos(x,y)) throw new InvalidOperationException("Unable to position the test pointer.");
    if (GetForegroundWindow()!=owner || !OwnsInputPoint(owner,popup,p)) throw new InvalidOperationException("Test window lost foreground or point ownership before input.");
    Input down=new Input(), up=new Input(); down.Data.Mouse.Flags=right?8u:2u; up.Data.Mouse.Flags=right?16u:4u;
    if (SendInput(2,new Input[]{down,up},Marshal.SizeOf(typeof(Input)))!=2) throw new InvalidOperationException("Test pointer input was blocked.");
  }
  [StructLayout(LayoutKind.Sequential)] private struct MenuBarInfo {
    public uint Size; public Rect Bounds; public IntPtr Menu, Popup; public uint Focus;
  }
  [DllImport("user32.dll")] private static extern bool GetMenuBarInfo(IntPtr hwnd,int objectId,int item,ref MenuBarInfo info);
  [DllImport("user32.dll")] private static extern int GetMenuItemCount(IntPtr menu);
  [DllImport("user32.dll")] private static extern uint GetMenuState(IntPtr menu,uint item,uint flags);
  [DllImport("user32.dll",CharSet=CharSet.Unicode)] private static extern int GetMenuString(IntPtr menu,uint item,System.Text.StringBuilder text,int capacity,uint flags);
  [DllImport("user32.dll")] private static extern bool GetMenuItemRect(IntPtr window,IntPtr menu,uint item,out Rect bounds);

  public static bool ClickPopupItem(IntPtr owner,string name) {
    IntPtr popup=PopupWindow(ProcessId(owner));
    if (popup==IntPtr.Zero || GetForegroundWindow()!=owner) return false;
    const int popupMenuObject=-4; // OBJID_CLIENT identifies the menu in a popup window.
    const uint byPosition=0x400, disabledOrGrayed=0x3;
    MenuBarInfo info=new MenuBarInfo(); info.Size=(uint)Marshal.SizeOf(typeof(MenuBarInfo));
    if (!GetMenuBarInfo(popup,popupMenuObject,0,ref info) || info.Menu==IntPtr.Zero) return false;
    int count=GetMenuItemCount(info.Menu);
    if (count<=0) return false;
    var text=new System.Text.StringBuilder(256);
    for (uint item=0; item<count; item++) {
      if (GetMenuString(info.Menu,item,text,text.Capacity,byPosition)==0 || text.ToString()!=name) continue;
      uint state=GetMenuState(info.Menu,item,byPosition);
      if (state==uint.MaxValue) return false;
      if ((state & disabledOrGrayed)!=0) throw new InvalidOperationException("Native menu item is disabled: "+name);
      Rect bounds;
      if (!GetMenuItemRect(IntPtr.Zero,info.Menu,item,out bounds)) return false;
      Point center=new Point(); center.X=(bounds.Left+bounds.Right)/2; center.Y=(bounds.Top+bounds.Bottom)/2;
      if (WindowFromPoint(center)!=popup) return false;
      ClickPoint(owner,popup,center.X,center.Y,false);
      return true;
    }
    throw new InvalidOperationException("Native popup does not contain "+name+".");
  }

  private static IntPtr PopupWindow(int pid) {
    IntPtr h=IntPtr.Zero;
    while ((h=FindWindowEx(IntPtr.Zero,h,"#32768",null)) != IntPtr.Zero) {
      uint owner; GetWindowThreadProcessId(h,out owner);
      if (owner==(uint)pid && IsWindowVisible(h)) return h;
    } return IntPtr.Zero;
  }
  public static bool HasPopup(int pid) { return PopupWindow(pid)!=IntPtr.Zero; }
}
'@
$script:Child = $null
$script:Window = [IntPtr]::Zero
$script:LastServicePixel = 'not sampled'
$script:Checks = New-Object 'System.Collections.Generic.List[string]'
$script:TestPids = New-Object 'System.Collections.Generic.List[int]'
$TestStarted = [DateTime]::UtcNow
# Keep Win32 rectangles and UIA bounds in the same physical screen pixels.
$PreviousDpiContext = [ChromeNative]::SetThreadDpiAwarenessContext([IntPtr](-4))
if ($PreviousDpiContext -eq [IntPtr]::Zero) { throw 'Unable to enable per-monitor physical-pixel measurements.' }
function Write-Test-Diagnostics {
  Write-Host 'Fresh test profile diagnostics (no personal accounts or service data):'
  Write-Host ([ChromeNative]::DesktopMetadata())
  Write-Host ('Last owned synthetic-service pixel: '+$script:LastServicePixel)
  if ($script:Window -ne [IntPtr]::Zero) {
    Write-Host ('Main: {0}; menu={1}' -f [ChromeNative]::WindowMetadata($script:Window),[ChromeNative]::GetMenu($script:Window))
    Write-Host ('Foreground: '+[ChromeNative]::WindowMetadata([ChromeNative]::GetForegroundWindow()))
    try {
      $Focused = [Windows.Automation.AutomationElement]::FocusedElement.Current
      Write-Host ('Focused control: {0}; {1}; pid={2}' -f $Focused.ControlType.ProgrammaticName,$Focused.Name,$Focused.ProcessId)
    } catch { Write-Host 'Focused control was unavailable.' }
    if ([ChromeNative]::GetForegroundWindow() -eq $script:Window -and [ChromeNative]::CaptionReady($script:Window,$false)) {
      if ([ChromeNative]::IsZoomed($script:Window)) { Save-Caption-Preview 'maximized' } else { Save-Caption-Preview 'normal' }
    }
    $Info=[ChromeNative]::Title($script:Window)
    foreach ($Index in @(2,3,5)) {
      $R=$Info.Buttons[$Index]; $P=New-Object ChromeNative+Point
      $P.X=[int](($R.Left+$R.Right)/2); $P.Y=[int](($R.Top+$R.Bottom)/2)
      Write-Host ('Caption {0}: rect={1},{2},{3},{4}; hit={5}; pointWindow={6}; state=0x{7:x}' -f $Index,$R.Left,$R.Top,$R.Right,$R.Bottom,[ChromeNative]::Hit($script:Window,$P),[ChromeNative]::WindowFromPoint($P),$Info.State[$Index])
    }
    try {
      $Nodes = (Root).FindAll([Windows.Automation.TreeScope]::Subtree,[Windows.Automation.Condition]::TrueCondition)
      Write-Host ('UIA node count: {0}' -f $Nodes.Count)
      for ($Index=0; $Index -lt [Math]::Min($Nodes.Count,120); $Index++) {
        $Current = $Nodes[$Index].Current
        $Name = $Current.Name -replace '[\r\n\t]',' '
        if ($Name.Length -gt 160) { $Name=$Name.Substring(0,160) }
        Write-Host ('UIA {0}: {1}; {2}; {3}' -f $Index,$Current.ControlType.ProgrammaticName,$Name,$Current.BoundingRectangle)
      }
    } catch { Write-Host 'UIA diagnostic enumeration was unavailable.' }
  }
  try {
    $Control = Find-Control 'Unified title bar' ([Windows.Automation.ControlType]::CheckBox)
    if ($null -ne $Control) {
      $Toggle = $Control.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern)
      Write-Host ('Preference UI: state={0}; enabled={1}; offscreen={2}' -f $Toggle.Current.ToggleState,$Control.Current.IsEnabled,$Control.Current.IsOffscreen)
    }
    $Data = Read-Settings
    $Property = $Data.PSObject.Properties['unifiedTitleBar']
    Write-Host ('Preference file: present={0}; value={1}' -f ($null -ne $Property),$(if ($Property -and $Property.Value -is [bool]) { $Property.Value } else { 'not a Boolean' }))
    $TextNodes = (Root).FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)
    $Found=0
    foreach ($Node in $TextNodes) {
      $Name=$Node.Current.Name
      if ($Name -match 'Unable to|Saved preference|Saved\.|Error:' -and $Found -lt 15) {
        if ($Name.Length -gt 240) { $Name=$Name.Substring(0,240) }
        Write-Host ('Preference status: '+$Name); $Found++
      }
    }
  } catch { Write-Host 'Preference diagnostics were unavailable.' }
  $Diagnostics = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Tauridium\diagnostics'
  foreach ($TestPid in $script:TestPids) {
    foreach ($Log in @(Get-ChildItem -LiteralPath $Diagnostics -Filter ('startup-*-{0}.log' -f $TestPid) -File -ErrorAction SilentlyContinue)) {
      if ($Log.LastWriteTimeUtc -ge $TestStarted) {
        Get-Content -LiteralPath $Log.FullName -Tail 40 | ForEach-Object { Write-Host $_ }
      }
    }
  }
}
function Wait-For([scriptblock]$Condition, [string]$Label, [int]$Seconds = 45) {
  $Deadline = [DateTime]::UtcNow.AddSeconds($Seconds)
  do {
    if (& $Condition) { return }
    if ($script:Child -and $script:Child.HasExited) { throw "Tauridium exited while waiting for $Label" }
    Start-Sleep -Milliseconds 150
  } while ([DateTime]::UtcNow -lt $Deadline)
  throw "Timed out waiting for $Label"
}
function Check([bool]$Passed, [string]$Label) {
  if (-not $Passed) { throw "Failed: $Label" }
  $script:Checks.Add($Label); Write-Host "PASS $Label"
}
function Root { return [Windows.Automation.AutomationElement]::FromHandle($script:Window) }
function Find-Control([string]$Name, [Windows.Automation.ControlType]$Type = $null) {
  $Condition = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::NameProperty,$Name)
  if ($null -ne $Type) {
    $Kind = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ControlTypeProperty,$Type)
    $Condition = New-Object Windows.Automation.AndCondition($Condition,$Kind)
  }
  return (Root).FindFirst([Windows.Automation.TreeScope]::Descendants,$Condition)
}
function Invoke-Control([string]$Name, [Windows.Automation.ControlType]$Type = [Windows.Automation.ControlType]::Button) {
  Wait-For { $null -ne (Find-Control $Name $Type) } $Name
  $Control = Find-Control $Name $Type
  $Pattern = $null
  # Menu items with a submenu expose ExpandCollapse, while ordinary buttons
  # expose Invoke. Use the provider's actual semantic action.
  if ($Control.TryGetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern,[ref]$Pattern)) {
    $Pattern.Expand()
  } elseif ($Control.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern,[ref]$Pattern)) {
    $Pattern.Invoke()
  } else {
    $Available = ($Control.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName }) -join ', '
    throw "Control $Name exposes neither menu expansion nor button invocation: $Available"
  }
}
function Prepare-Hosted-Desktop {
  Write-Host ('Hosted desktop: '+[ChromeNative]::DesktopMetadata())
  # A fresh windows-11-arm image can leave a full-screen WWAHost onboarding
  # window above desktop apps. Check the overlay window itself since the shell
  # can keep the host process alive after it dismisses a window.
  $Foreground = [ChromeNative]::GetForegroundWindow()
  $OverlayProcessId = [ChromeNative]::ProcessId($Foreground)
  $Owner = Get-Process -Id $OverlayProcessId -ErrorAction SilentlyContinue
  if (-not $Owner) { return }
  try {
    if ($Owner.ProcessName -ne 'WWAHost') { return }
    [ChromeNative]::MinimizeHostedOverlay($Foreground,$OverlayProcessId)
    Wait-For { [ChromeNative]::HostedOverlayCleared($Foreground,$OverlayProcessId) } 'fresh-host WWAHost overlay to clear' 15
    Write-Host 'Cleared the foreground fresh-host WWAHost window for isolated native GUI validation.'
  } finally { $Owner.Dispose() }
}
function Start-Tauridium {
  Prepare-Hosted-Desktop
  $script:Child = Start-Process -FilePath $Binary -ArgumentList '--startup-diagnostics' -PassThru
  $script:TestPids.Add($script:Child.Id)
  $script:Window = [IntPtr]::Zero
  Wait-For { $script:Window = [ChromeNative]::MainWindow($script:Child.Id); $script:Window -ne [IntPtr]::Zero } 'captioned application window'
  Activate-Tauridium
  Wait-For { $null -ne (Find-Control 'Application' ([Windows.Automation.ControlType]::MenuBar)) -or [ChromeNative]::GetMenu($script:Window) -ne [IntPtr]::Zero } 'application menus'
  Wait-For { $null -ne (Find-Control 'Tauridium' ([Windows.Automation.ControlType]::Document)) } 'local shell document'
  Activate-Tauridium
}
function Activate-Tauridium {
  Wait-For { [ChromeNative]::Activate($script:Window) } 'foreground application window'
}
function Stop-Tauridium {
  [ChromeNative]::PostMessageW($script:Window,0x10,[IntPtr]::Zero,[IntPtr]::Zero) | Out-Null
  if (-not $script:Child.WaitForExit(15000)) { throw 'Normal application close did not exit.' }
  $script:Child.Dispose(); $script:Child = $null
}
function Test-Native-Caption-Glyphs {
  # Independent pixel proof: enabled hit targets alone did not catch an opaque
  # paint layer hiding Windows' glyphs. Inspect only our own uncovered controls.
  $Info=[ChromeNative]::Title($script:Window)
  $Scale=[double][ChromeNative]::GetDpiForWindow($script:Window)/96.0
  foreach ($Index in @(2,3)) {
    $R=$Info.Buttons[$Index]; $Inset=[int][Math]::Ceiling(10*$Scale); $Vertical=[int][Math]::Ceiling(4*$Scale)
    $Width=$R.Right-$R.Left-2*$Inset; $Height=$R.Bottom-$R.Top-2*$Vertical
    if ($Width -le 0 -or $Height -le 0) { return $false }
    $Bitmap=New-Object Drawing.Bitmap($Width,$Height)
    $Graphics=[Drawing.Graphics]::FromImage($Bitmap)
    try {
      $Graphics.CopyFromScreen(($R.Left+$Inset),($R.Top+$Vertical),0,0,$Bitmap.Size)
      $Minimum=255; $Maximum=0
      for ($X=0; $X -lt $Width; $X++) { for ($Y=0; $Y -lt $Height; $Y++) {
        $Color=$Bitmap.GetPixel($X,$Y); $Level=([int]$Color.R+[int]$Color.G+[int]$Color.B)/3
        $Minimum=[Math]::Min($Minimum,$Level); $Maximum=[Math]::Max($Maximum,$Level)
      } }
      if (($Maximum-$Minimum) -lt 48) { return $false }
    } finally { $Graphics.Dispose(); $Bitmap.Dispose() }
  }
  return $true
}
function Check-Menu-Mode([bool]$Unified, [string]$Label) {
  # Startup refreshes can briefly detach and replace an HMENU. Require the
  # expected mode and handle to settle; a single cross-thread read can catch
  # that documented-in-diagnostics replacement interval.
  $Probe=@{ Since=$null; Menu=[IntPtr]::Zero }
  Wait-For {
    $Menu=[ChromeNative]::GetMenu($script:Window)
    if (($Menu -eq [IntPtr]::Zero) -ne $Unified) { $Probe.Since=$null; return $false }
    if ($null -eq $Probe.Since -or $Probe.Menu -ne $Menu) { $Probe.Since=[DateTime]::UtcNow; $Probe.Menu=$Menu }
    return ([DateTime]::UtcNow-$Probe.Since).TotalMilliseconds -ge 300
  } $Label
  Check $true $Label
}
function Check-Caption([bool]$Unified = $true) {
  Activate-Tauridium
  Check ([ChromeNative]::HasCaptionStyles($script:Window)) 'native caption, sizing, system menu and min/max styles remain present'
  Wait-For { [ChromeNative]::CaptionReady($script:Window,$Unified) } 'settled and enabled native caption targets'
  $Info = [ChromeNative]::Title($script:Window)
  foreach ($Entry in @(@(2,8,'minimize'),@(3,9,'maximize'),@(5,20,'close'))) {
    $R = $Info.Buttons[$Entry[0]]
    Check ($R.Right -gt $R.Left -and $R.Bottom -gt $R.Top) "native $($Entry[2]) rectangle exists"
    $P = New-Object ChromeNative+Point
    $P.X = [int](($R.Left+$R.Right)/2); $P.Y = [int](($R.Top+$R.Bottom)/2)
    Check ([ChromeNative]::WindowFromPoint($P) -eq $script:Window) "native $($Entry[2]) is not covered by a WebView"
    if ($Unified) {
      Check ([ChromeNative]::Hit($script:Window,$P) -eq $Entry[1]) "unified native $($Entry[2]) hit test"
    }
    Check (($Info.State[$Entry[0]] -band 0x8001) -eq 0) "native $($Entry[2]) is visible and enabled"
  }
  Wait-For { Test-Native-Caption-Glyphs } 'visibly drawn native caption glyphs'
  Check $true 'native minimize and maximize glyphs are visibly drawn'
}
function Save-Caption-Preview([string]$Name) {
  if (-not $CaptureCaptionPreview) { return }
  if (Test-Path -LiteralPath (Join-Path $Output ('caption-'+$Name+'.png'))) { return }
  # Only the empty, account-free test window's title row; never the desktop,
  # service content, settings, or a personal profile. Exact files are staged.
  $R=New-Object ChromeNative+Rect
  if (-not [ChromeNative]::GetWindowRect($script:Window,[ref]$R)) { throw 'Unable to measure the caption preview.' }
  $Screen=[Windows.Forms.Screen]::FromHandle($script:Window).Bounds
  $Left=[Math]::Max($R.Left,$Screen.Left); $Top=[Math]::Max($R.Top,$Screen.Top)
  $Width=[Math]::Min($R.Right,$Screen.Right)-$Left
  $Height=[int][Math]::Ceiling(32.0*[ChromeNative]::GetDpiForWindow($script:Window)/96.0)
  $Probe=@{ Hash=$null; Since=$null; Bytes=$null }
  Wait-For {
    $Bitmap=New-Object Drawing.Bitmap($Width,$Height)
    $Graphics=[Drawing.Graphics]::FromImage($Bitmap)
    $Stream=New-Object IO.MemoryStream
    $Digest=[Security.Cryptography.SHA256]::Create()
    try {
      $Graphics.CopyFromScreen($Left,$Top,0,0,$Bitmap.Size)
      $Bitmap.Save($Stream,[Drawing.Imaging.ImageFormat]::Png)
      $Bytes=$Stream.ToArray(); $Hash=[Convert]::ToBase64String($Digest.ComputeHash($Bytes))
      if ($Probe.Hash -ne $Hash) { $Probe.Hash=$Hash; $Probe.Since=[DateTime]::UtcNow }
      $Probe.Bytes=$Bytes
      return ([DateTime]::UtcNow-$Probe.Since).TotalMilliseconds -ge 300
    } finally { $Digest.Dispose(); $Stream.Dispose(); $Graphics.Dispose(); $Bitmap.Dispose() }
  } 'stable caption preview after native animation'
  [IO.File]::WriteAllBytes((Join-Path $Output ('caption-'+$Name+'.png')),$Probe.Bytes)
  $Files=@('caption-normal.png','caption-maximized.png') | Where-Object { Test-Path -LiteralPath (Join-Path $Output $_) -PathType Leaf } | ForEach-Object {
    @{ path=$_; sha256=(Get-FileHash -LiteralPath (Join-Path $Output $_) -Algorithm SHA256).Hash.ToLowerInvariant() }
  }
  $Version=(Get-Content -LiteralPath (Join-Path $PSScriptRoot '../src-tauri/tauri.conf.json') -Raw -Encoding UTF8 | ConvertFrom-Json).version
  $Manifest=@{ version=$Version; scope='fresh-account-free-caption-only'; files=@($Files) }
  [IO.File]::WriteAllText((Join-Path $Output 'caption-manifest.json'),($Manifest | ConvertTo-Json -Depth 5),$Utf8)
}
function Check-Caption-Interaction([bool]$Unified = $true) {
  # Real input reaches DWM's standard-frame routing; manually sending
  # WM_NCHITTEST alone does not exercise that path. Keep exact 8/9/20
  # assertions for our custom frame and verify actual controls in both modes.
  Activate-Tauridium
  [ChromeNative]::ClickCaption($script:Window,3)
  Wait-For { [ChromeNative]::IsZoomed($script:Window) } 'native maximize button'
  Wait-For { [ChromeNative]::CaptionReady($script:Window,$Unified) } 'maximized native caption targets'
  if (-not (Test-Path -LiteralPath (Join-Path $Output 'caption-maximized.png'))) { Save-Caption-Preview 'maximized' }
  Activate-Tauridium
  [ChromeNative]::ClickCaption($script:Window,3)
  Wait-For { -not [ChromeNative]::IsZoomed($script:Window) } 'native restore button'
  Wait-For { [ChromeNative]::CaptionReady($script:Window,$Unified) } 'restored native caption targets'
  Activate-Tauridium
  [ChromeNative]::ClickCaption($script:Window,2)
  Wait-For { [ChromeNative]::IsIconic($script:Window) } 'native minimize button'
  [ChromeNative]::ShowWindow($script:Window,9) | Out-Null
  Wait-For { -not [ChromeNative]::IsIconic($script:Window) } 'restored minimized window'
  Activate-Tauridium
  Check $true 'native caption buttons maximize, restore and minimize through real mouse input'
}
function Outer-Size {
  $R = New-Object ChromeNative+Rect
  if (-not [ChromeNative]::GetWindowRect($script:Window,[ref]$R)) { throw 'Unable to read the test window rectangle.' }
  return @(($R.Right - $R.Left), ($R.Bottom - $R.Top))
}
function Open-Advanced {
  Activate-Tauridium
  # UIA Invoke completes before account-free startup finishes and does not move
  # keyboard focus out of the separate title-bar webview. Wait for the local
  # shell, then focus a harmless shell control before sending its shortcut.
  Wait-For {
    $Control=Find-Control 'Collapse sidebar' ([Windows.Automation.ControlType]::Button)
    $Control -and $Control.Current.IsEnabled -and -not $Control.Current.IsOffscreen
  } 'ready local sidebar'
  # UIA can report DOM focus while native input still targets the sibling
  # title-bar controller. Click neutral main-shell text to route real input,
  # then establish the same precise DOM focus and test the Settings shortcut.
  $MainFocus=@{ Point=$null }
  Wait-For {
    $Label=Find-Control 'Local' ([Windows.Automation.ControlType]::Text)
    if (-not $Label -or $Label.Current.IsOffscreen) { return $false }
    $Bounds=$Label.Current.BoundingRectangle
    if ($Bounds.IsEmpty -or $Bounds.Width -le 0 -or $Bounds.Height -le 0) { return $false }
    foreach ($Value in @($Bounds.Left,$Bounds.Top,$Bounds.Width,$Bounds.Height)) {
      if ([Double]::IsNaN($Value) -or [Double]::IsInfinity($Value)) { return $false }
    }
    $Point=New-Object ChromeNative+Point
    $Point.X=[int]($Bounds.Left+$Bounds.Width/2); $Point.Y=[int]($Bounds.Top+$Bounds.Height/2)
    if (-not [ChromeNative]::OwnsPoint($script:Window,$Point)) { return $false }
    $MainFocus.Point=$Point
    return $true
  } 'uncovered neutral main-shell focus target'
  [ChromeNative]::ClickPoint($script:Window,$MainFocus.Point.X,$MainFocus.Point.Y,$false)
  (Find-Control 'Collapse sidebar' ([Windows.Automation.ControlType]::Button)).SetFocus()
  Wait-For {
    $Control=Find-Control 'Collapse sidebar' ([Windows.Automation.ControlType]::Button)
    $Control -and $Control.Current.HasKeyboardFocus
  } 'main shell keyboard focus'
  # Verify the real shortcut's result. Retry a missed chord after restore
  # once, while Settings is still closed.
  $Shortcut=@{ Attempts=0; SentAt=[DateTime]::MinValue }
  Wait-For {
    $Search=Find-Control 'Search settings'
    if ($Search -and -not $Search.Current.IsOffscreen) { return $true }
    if ($Shortcut.Attempts -ge 2 -or ([DateTime]::UtcNow-$Shortcut.SentAt).TotalSeconds -lt 4) { return $false }
    $Control=Find-Control 'Collapse sidebar' ([Windows.Automation.ControlType]::Button)
    if ($Control -and $Control.Current.HasKeyboardFocus -and [ChromeNative]::GetForegroundWindow() -eq $script:Window) {
      [ChromeNative]::SettingsShortcut($script:Window)
      $Shortcut.Attempts++
      $Shortcut.SentAt=[DateTime]::UtcNow
    }
    return $false
  } 'Settings opens with the native keyboard shortcut'
  Invoke-Control 'Advanced'
  Wait-For { $null -ne (Find-Control 'Unified title bar' ([Windows.Automation.ControlType]::CheckBox)) } 'title-bar setting'
}
function Search-Settings-Value {
  $Control = Find-Control 'Search settings'
  if ($null -eq $Control) { return $null }
  $Pattern = $null
  if (-not $Control.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern,[ref]$Pattern)) {
    throw 'Editable Settings search must expose the accessible Value pattern.'
  }
  return $Pattern.Current.Value
}
function Test-ControlFocus([Windows.Automation.AutomationElement]$Control) {
  if ($null -eq $Control) { return $false }
  try {
    $Focused = [Windows.Automation.AutomationElement]::FocusedElement
    $Walker = [Windows.Automation.TreeWalker]::RawViewWalker
    # WebView2 can expose keyboard focus on an edit inside its combo box.
    while ($null -ne $Focused) {
      if ($Control.Equals($Focused)) { return $true }
      $Focused = $Walker.GetParent($Focused)
    }
  } catch [Windows.Automation.ElementNotAvailableException] {
    return $false
  }
  return $false
}
function Test-SettingsSearchFocus {
  if (Test-ControlFocus (Find-Control 'Search settings')) { return $true }
  # With aria-activedescendant, WebView2 reports the highlighted option as
  # focused to UI Automation while the text input continues to receive keys.
  $Results = Find-Control 'Matching settings' ([Windows.Automation.ControlType]::List)
  return (Test-ControlFocus $Results)
}
function Search-Settings-For([string]$Query, [string]$SelectionKeys = '{ENTER}', [switch]$FromAdvancedShortcut) {
  Activate-Tauridium
  if ($FromAdvancedShortcut) {
    # A foreground HWND alone does not establish keyboard focus in the shell.
    $Tab = Find-Control 'Advanced' ([Windows.Automation.ControlType]::Button)
    $Tab.SetFocus()
    Wait-For { Test-ControlFocus $Tab } 'Advanced tab keyboard focus before Ctrl+F'
    [Windows.Forms.SendKeys]::SendWait('^f')
    Wait-For { Test-SettingsSearchFocus } 'scoped Ctrl+F focuses Settings search'
  } else {
    # Exercise search and navigation independently of the shortcut or the last
    # native control to own focus (for example after a clipboard operation).
    (Find-Control 'Search settings').SetFocus()
    Wait-For { Test-SettingsSearchFocus } 'Settings search keyboard focus'
  }
  [ChromeNative]::SettingsSearchText($script:Window, $Query)
  # UI Automation can report focus before WebView2 routes keyboard input to
  # the edit. Replace the query once if its value has not caught up.
  $RetryAt = [DateTime]::UtcNow.AddSeconds(3)
  Wait-For { (Search-Settings-Value) -ceq $Query -or [DateTime]::UtcNow -ge $RetryAt } 'initial Settings search input'
  if ((Search-Settings-Value) -cne $Query) {
    Activate-Tauridium
    (Find-Control 'Search settings').SetFocus()
    Wait-For { Test-SettingsSearchFocus } 'Settings search keyboard focus before retry'
    [ChromeNative]::SettingsSearchText($script:Window, $Query)
  }
  Wait-For { (Search-Settings-Value) -ceq $Query -and (Test-SettingsSearchFocus) } "Settings search value for '$Query'"
  [Windows.Forms.SendKeys]::SendWait($SelectionKeys)
}
function Test-Settings-Search {
  # Navigation must not edit a setting, start an action, or persist the query.
  $Before = (Read-Settings | ConvertTo-Json -Depth 20 -Compress)
  Search-Settings-For 'show service names' -FromAdvancedShortcut
  Wait-For { [Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq 'Show service names' } 'search opens Services and focuses its exact control'
  Search-Settings-For 'theme'
  Wait-For { [Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq 'Theme' } 'search opens Appearance and focuses Theme'
  Search-Settings-For 'sidebar spacing' '{DOWN}{ENTER}'
  Wait-For { [Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq 'Expanded service item spacing' } 'arrow navigation selects the second matching setting'
  Search-Settings-For 'unified title bar'
  Wait-For { [Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq 'Unified title bar' } 'search exposes the Windows title-bar setting'
  Search-Settings-For 'Advanced'
  Wait-For {
    $Control = Find-Control 'Unified title bar' ([Windows.Automation.ControlType]::CheckBox)
    $null -ne $Control -and -not $Control.Current.IsOffscreen
  } 'whole-tab search opens the first Settings section'
  Check ((Read-Settings | ConvertTo-Json -Depth 20 -Compress) -eq $Before) 'Settings search navigation leaves persisted preferences unchanged'
  Invoke-Control 'Clear settings search'
  Wait-For { (Search-Settings-Value) -eq '' } 'clear search clears its actual editable value'
}
function Invoke-Support-Clipboard($Worker, [bool]$Write, [string]$Value = '') {
  $Worker.Commands.Clear()
  $Worker.Streams.Error.Clear()
  if ($Write) {
    [void]$Worker.AddScript('param($Text) [Windows.Forms.Clipboard]::SetText($Text)').AddArgument($Value)
  } else {
    [void]$Worker.AddScript('[Windows.Forms.Clipboard]::GetText()')
  }
  $Values = @($Worker.Invoke())
  if ($Worker.HadErrors) { throw 'The isolated support clipboard fixture failed.' }
  if (-not $Write) {
    if ($Values.Count -eq 0) { return '' }
    return ([string]$Values[0]).Replace("`r`n", "`n")
  }
}
function Test-Support-Information {
  if (-not ('SupportClipboardLock' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class SupportClipboardLock {
  [DllImport("user32.dll", SetLastError=true)]
  public static extern bool OpenClipboard(IntPtr owner);
  [DllImport("user32.dll", SetLastError=true)]
  public static extern bool CloseClipboard();
  [DllImport("user32.dll")]
  public static extern IntPtr GetOpenClipboardWindow();
}
'@
  }
  # Use an explicit STA worker on both PowerShell 5.1 and 7. Every clipboard read
  # follows a write of this fixture's own canary/report, never private user data.
  $Space = [RunspaceFactory]::CreateRunspace()
  $Space.ApartmentState = 'STA'
  $Space.ThreadOptions = 'ReuseThread'
  $Space.Open()
  $Worker = [PowerShell]::Create()
  $Worker.Runspace = $Space
  try {
    [void]$Worker.AddScript('Add-Type -AssemblyName System.Windows.Forms').Invoke()
    if ($Worker.HadErrors) { throw 'Clipboard fixture initialization failed.' }
    Invoke-Support-Clipboard $Worker $true 'synthetic support clipboard canary'
    $Before = Read-Settings | ConvertTo-Json -Depth 20 -Compress
    Search-Settings-For 'support information'
    Wait-For { $null -ne (Find-Control 'Copy support information') } 'support report action'
    Check ((Invoke-Support-Clipboard $Worker $false) -ceq 'synthetic support clipboard canary') 'support navigation does not copy automatically'
    Invoke-Control 'Copy support information'
    Wait-For { $null -ne (Find-Control 'Support information copied.') } 'native support copy acknowledgement'
    $Report = Invoke-Support-Clipboard $Worker $false
    Check ($Report.StartsWith("``````text`nTauridium support information`n")) 'native support report reaches the Windows clipboard'
    Check ($Report.Contains('Build mode: production') -and $Report.Contains('WebView engine: WebView2')) 'support report identifies the real Windows production runtime'
    Check (-not $Report.Contains($ProfileRoot) -and -not $Report.Contains('synthetic support clipboard canary')) 'support report excludes profile paths and previous clipboard data'
    Invoke-Control 'Preview support information'
    Wait-For { $null -ne (Find-Control 'Support information preview') } 'selectable support preview'
    $Preview = Find-Control 'Support information preview'
    $Pattern = $Preview.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
    Check $Pattern.Current.IsReadOnly 'support preview is read only'
    Check ($Pattern.Current.Value.Replace("`r`n", "`n") -ceq $Report) 'support preview exactly matches the copied report'
    Invoke-Support-Clipboard $Worker $true 'synthetic manual-copy canary'
    Activate-Tauridium
    $Preview.SetFocus()
    Wait-For { [Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq 'Support information preview' } 'support preview keyboard focus'
    [Windows.Forms.SendKeys]::SendWait('^a^c')
    Wait-For { (Invoke-Support-Clipboard $Worker $false) -ceq $Report } 'manual support preview copy fallback'
    # A NULL owner allows another NULL-owner opener on Windows. Associate the
    # lock with our real fixture window so it actually blocks native copying.
    if (-not [SupportClipboardLock]::OpenClipboard($script:Window)) {
      throw 'Could not establish the controlled clipboard-busy fixture.'
    }
    try {
      Check ([SupportClipboardLock]::GetOpenClipboardWindow() -eq $script:Window) 'controlled fixture holds the named clipboard lock'
      Invoke-Control 'Copy support information'
      Wait-For { $null -ne (Find-Control 'Unable to copy support information. Open the preview and copy it manually, or try again.') } 'clipboard-busy manual fallback'
      Check ((Find-Control 'Copy support information').Current.IsEnabled) 'copy action recovers after a native clipboard failure'
      Check ($Pattern.Current.Value.Replace("`r`n", "`n") -ceq $Report) 'clipboard failure preserves the selectable preview'
    } finally {
      [void][SupportClipboardLock]::CloseClipboard()
    }
    Check ((Invoke-Support-Clipboard $Worker $false) -ceq $Report) 'a busy clipboard does not erase its previous report'
    Invoke-Control 'Copy support information'
    Wait-For { $null -ne (Find-Control 'Support information copied.') } 'native clipboard retry'
    Check ((Read-Settings | ConvertTo-Json -Depth 20 -Compress) -ceq $Before) 'support report collection does not persist settings'
    Search-Settings-For 'Advanced'
  } finally {
    $Worker.Dispose()
    $Space.Dispose()
  }
}
function Read-Settings([string]$Path = $Settings) {
  $Stream = [IO.File]::Open($Path,[IO.FileMode]::Open,[IO.FileAccess]::Read,([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
  $Reader = New-Object IO.StreamReader($Stream)
  try { return ($Reader.ReadToEnd() | ConvertFrom-Json) } finally { $Reader.Dispose() }
}
function Toggle-Chrome([bool]$Enabled) {
  $Before = if ($Enabled) { [Windows.Automation.ToggleState]::Off } else { [Windows.Automation.ToggleState]::On }
  $Expected = if ($Enabled) { [Windows.Automation.ToggleState]::On } else { [Windows.Automation.ToggleState]::Off }
  Wait-For {
    $Control=Find-Control 'Unified title bar' ([Windows.Automation.ControlType]::CheckBox)
    $Control.Current.IsEnabled -and $Control.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq $Before
  } 'current title-bar checkbox state'
  # Exercise the user's keyboard action and confirm the UI transition before
  # checking durable storage independently.
  Activate-Tauridium
  $Control = Find-Control 'Unified title bar' ([Windows.Automation.ControlType]::CheckBox)
  $Control.SetFocus()
  Wait-For { Test-ControlFocus $Control } 'focused title-bar checkbox'
  [ChromeNative]::ToggleSettingsCheckbox($script:Window)
  Wait-For {
    (Find-Control 'Unified title bar' ([Windows.Automation.ControlType]::CheckBox)).GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq $Expected
  } 'changed title-bar checkbox state'
  Wait-For { $Value=Read-Settings; $Value.PSObject.Properties['unifiedTitleBar'] -and $Value.unifiedTitleBar -is [bool] -and $Value.unifiedTitleBar -eq $Enabled } 'saved title-bar preference'
}
function Visible-Service-Item([string]$Name) {
  $Control=Find-Control $Name ([Windows.Automation.ControlType]::MenuItem)
  if ($Control -and -not $Control.Current.IsOffscreen) { return $Control }
  return $null
}
function Click-Service-Row {
  Activate-Tauridium
  $Probe=@{ Geometry=$null; Since=$null; Point=$null }
  # A rendered service document does not mean the sibling sidebar has settled
  # after native restore/DPI/layout. Wait for fresh UIA geometry and real native
  # point ownership; never relax ClickPoint's final fail-closed ownership check.
  Wait-For {
    if ([ChromeNative]::GetForegroundWindow() -ne $script:Window) { $Probe.Since=$null; return $false }
    $Row=Find-Control 'Beta fixture' ([Windows.Automation.ControlType]::Button)
    if (-not $Row -or $Row.Current.IsOffscreen) { $Probe.Since=$null; return $false }
    $R=$Row.Current.BoundingRectangle
    if ($R.IsEmpty -or $R.Width -le 16 -or $R.Height -le 0) { $Probe.Since=$null; return $false }
    foreach ($Value in @($R.Left,$R.Top,$R.Right,$R.Bottom)) {
      if ([Double]::IsNaN($Value) -or [Double]::IsInfinity($Value)) { $Probe.Since=$null; return $false }
    }
    $Point=New-Object ChromeNative+Point
    $Point.X=[int]($R.Right-8); $Point.Y=[int]($R.Top+$R.Height/2)
    if (-not [ChromeNative]::OwnsPoint($script:Window,$Point)) { $Probe.Since=$null; return $false }
    $Geometry='{0},{1},{2},{3}' -f $Point.X,$Point.Y,$R.Width,$R.Height
    if ($Probe.Geometry -ne $Geometry -or $null -eq $Probe.Since) {
      $Probe.Geometry=$Geometry; $Probe.Since=[DateTime]::UtcNow
    }
    $Probe.Point=$Point
    return ([DateTime]::UtcNow-$Probe.Since).TotalMilliseconds -ge 300
  } 'stable uncovered synthetic sidebar service'
  [ChromeNative]::ClickPoint($script:Window,$Probe.Point.X,$Probe.Point.Y,$true)
}
function Open-Service-Menu {
  Click-Service-Row
  Wait-For {
    if ([ChromeNative]::GetForegroundWindow() -ne $script:Window) {
      throw ('Test window lost foreground while opening the styled service menu: '+[ChromeNative]::WindowMetadata([ChromeNative]::GetForegroundWindow()))
    }
    $null -ne (Visible-Service-Item 'Duplicate')
  } 'styled service menu'
  if ([ChromeNative]::HasPopup($script:Child.Id)) { throw 'Styled menu unexpectedly used the system fallback.' }
}
function Test-Service-Pixel([int]$X,[int]$Y) {
  $Point=New-Object ChromeNative+Point; $Point.X=$X; $Point.Y=$Y
  # A covering host window is an unavailable sample. Neither color assertion
  # can succeed until this point is actually owned by the fixture.
  if (-not [ChromeNative]::OwnsPoint($script:Window,$Point)) { return $null }
  $Bitmap=New-Object Drawing.Bitmap(1,1); $Graphics=[Drawing.Graphics]::FromImage($Bitmap)
  try {
    $Graphics.CopyFromScreen($X,$Y,0,0,$Bitmap.Size)
    if (-not [ChromeNative]::OwnsPoint($script:Window,$Point)) { return $null }
    $Pixel=$Bitmap.GetPixel(0,0)
    $script:LastServicePixel=('x={0}; y={1}; RGB={2},{3},{4}' -f $X,$Y,$Pixel.R,$Pixel.G,$Pixel.B)
    return $Pixel.R -lt 80 -and $Pixel.G -gt 180 -and $Pixel.B -gt 100 -and $Pixel.B -lt 210
  } finally { $Graphics.Dispose(); $Bitmap.Dispose() }
}
function Test-Service-Menus {
  $Fixture=Join-Path $Output 'synthetic-service'; [IO.Directory]::CreateDirectory($Fixture) | Out-Null
  [IO.File]::WriteAllText((Join-Path $Fixture 'fixture.html'),'<!doctype html><meta charset="utf-8"><style>html,body{margin:0;min-height:100%;background:#20e0a0;color:#111}</style><h1>REAL NATIVE SERVICE VIEW</h1><p>Account-free service menu fixture</p>',$Utf8)
  $BetaFixture=(Join-Path $Fixture 'fixture-beta.html')
  $BetaPage=[IO.File]::ReadAllText((Join-Path $Fixture 'fixture.html')) -replace 'Account-free service menu fixture','BETA LIFECYCLE FIXTURE'
  [IO.File]::WriteAllText($BetaFixture,$BetaPage,$Utf8)
  $Python=(Get-Command python.exe -ErrorAction Stop).Source
  $Server=Start-HttpFixtureServer -Python $Python -Directory $Fixture
  try {
    Wait-HttpFixtureServer $Server -Seconds 30
    $Port = $Server.Port
    $Services=@(
      @{id='menu-alpha';name='Alpha fixture';recipeId='custom-website';isEnabled=$true;isLocalRecipe=$true;order=0;customUrl="http://127.0.0.1:$Port/fixture.html?alpha"},
      @{id='menu-beta';name='Beta fixture';recipeId='custom-website';isEnabled=$true;isLocalRecipe=$true;isNotificationEnabled=$true;order=1;customUrl="http://127.0.0.1:$Port/fixture-beta.html"}
    )
    [IO.File]::WriteAllText((Join-Path $ProfileRoot 'session.json'),'{"mode":"local","version":1}',$Utf8)
    [IO.File]::WriteAllText((Join-Path $ProfileRoot 'local_profile.json'),(@{version=1;services=$Services;workspaces=@()} | ConvertTo-Json -Depth 6),$Utf8)
    foreach ($Mode in @('unified','classic','native','prewarmed')) {
      $Config=Read-Settings
      foreach ($Entry in @{
        unifiedTitleBar=($Mode -ne 'classic'); prettyServiceContextMenu=($Mode -ne 'native'); prewarmServiceContextMenu=($Mode -eq 'prewarmed');
        performanceMode='balanced'; preloadServices=$false; fetchMissingServiceIcons=$false; serviceZoomLevels=@{}; theme='dark'; closeToSystemTray=$false
        adaptiveWebviewLifecycle=($Mode -eq 'unified')
      }.GetEnumerator()) { $Config | Add-Member -NotePropertyName $Entry.Key -NotePropertyValue $Entry.Value -Force }
      [IO.File]::WriteAllText($Settings,($Config | ConvertTo-Json -Depth 12),$Utf8)
      Start-Tauridium
      Wait-For { $null -ne (Find-Control 'REAL NATIVE SERVICE VIEW') } 'rendered native service document'
      if ($Mode -eq 'prewarmed') {
        $Diagnostics = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Tauridium\diagnostics'
        Wait-For {
          $Logs = @(Get-ChildItem -LiteralPath $Diagnostics -Filter ('startup-*-{0}.log' -f $script:Child.Id) -File -ErrorAction SilentlyContinue)
          $Logs.Count -gt 0 -and (Select-String -LiteralPath $Logs.FullName -SimpleMatch 'event=service_menu.renderer.created ' -Quiet)
        } 'styled menu renderer before any right-click'
        Check ([ChromeNative]::GetForegroundWindow() -eq $script:Window) 'service menu pre-warming leaves Tauridium active'
        Check ($null -eq (Visible-Service-Item 'Duplicate')) 'pre-warming leaves the service menu hidden'
        Check-Caption
        Open-Service-Menu
        [Windows.Forms.SendKeys]::SendWait('{ESC}')
        Wait-For { $null -eq (Visible-Service-Item 'Duplicate') } 'dismissed pre-warmed menu'
        Check $true 'first right-click opens the pre-warmed styled menu'
        Stop-Tauridium; continue
      }
      if ($Mode -eq 'native') {
        Click-Service-Row
        Wait-For { [ChromeNative]::HasPopup($script:Child.Id) } 'system service menu preference'
        [Windows.Forms.SendKeys]::SendWait('{ESC}')
        Wait-For { -not [ChromeNative]::HasPopup($script:Child.Id) } 'dismissed system service menu'
        Check $true 'native service menu preference opens and dismisses a real system popup'
        Stop-Tauridium; continue
      }
      Click-Service-Row
      $Outer=New-Object ChromeNative+Rect; [ChromeNative]::GetWindowRect($script:Window,[ref]$Outer) | Out-Null
      [ChromeNative]::ClickPoint($script:Window,($Outer.Right-90),($Outer.Bottom-150),$false)
      $CancelledDeadline=[DateTime]::UtcNow.AddSeconds(10)
      do {
        if ((Visible-Service-Item 'Duplicate') -or [ChromeNative]::HasPopup($script:Child.Id)) { throw 'A cancelled opening appeared after clicking the native service.' }
        Start-Sleep -Milliseconds 100
      } while ([DateTime]::UtcNow -lt $CancelledDeadline)
      Check $true "$Mode clicking the native service cancels a cold menu opening"
      Open-Service-Menu
      foreach ($Name in @('Settings','Reload','Zoom in (110%)','Zoom out (90%)','Duplicate','Disable')) {
        Wait-For { $null -ne (Visible-Service-Item $Name) } "visible styled row $Name"
      }
      $Zoom=(Visible-Service-Item 'Zoom in (110%)').Current.BoundingRectangle
      $Row=(Find-Control 'Beta fixture' ([Windows.Automation.ControlType]::Button)).Current.BoundingRectangle
      Check ($Zoom.Left -ge $Row.Right-2) "$Mode service menu extends over the native service area"
      $Service=(Find-Control 'REAL NATIVE SERVICE VIEW').Current.BoundingRectangle
      $X=[int][Math]::Max($Zoom.Left+12,$Service.Left+20); $Y=[int]($Zoom.Top+$Zoom.Height/2)
      Check ($X -lt $Zoom.Right-8) "$Mode sampled menu point actually overlaps the service document"
      Write-Host ('Synthetic menu overlap: menu={0}; service={1}; sample={2},{3}' -f $Zoom,$Service,$X,$Y)
      [Windows.Forms.SendKeys]::SendWait('{ESC}')
      Wait-For { $null -eq (Visible-Service-Item 'Duplicate') } 'dismissed styled popup'
      Wait-For {
        if ([ChromeNative]::GetForegroundWindow() -ne $script:Window) { Activate-Tauridium }
        (Test-Service-Pixel $X $Y) -eq $true
      } 'uncovered bright native service pixels'
      Open-Service-Menu
      Wait-For {
        (Visible-Service-Item 'Duplicate') -and (Test-Service-Pixel $X $Y) -eq $false
      } 'styled menu painted above native service pixels'
      [ChromeNative]::ClickPoint($script:Window,$X,$Y,$false)
      Wait-For {
        $Map=(Read-Settings).serviceZoomLevels
        $Map.PSObject.Properties['menu-beta'] -and $Map.'menu-beta' -gt 100
      } 'real overlapping menu click updates the inactive target service'
      $Map=(Read-Settings).serviceZoomLevels
      Check (-not $Map.PSObject.Properties['menu-alpha']) "$Mode menu action does not change the active service"
      Open-Service-Menu
      # Check Reset at the non-default zoom where Windows UI Automation
      # should expose it as an actionable item.
      Wait-For {
        $Reset=Visible-Service-Item 'Reset zoom (100%)'
        $Reset -and $Reset.Current.IsEnabled
      } 'visible enabled reset zoom action'
      $Outer=New-Object ChromeNative+Rect; [ChromeNative]::GetWindowRect($script:Window,[ref]$Outer) | Out-Null
      [ChromeNative]::ClickPoint($script:Window,($Outer.Right-90),($Outer.Bottom-150),$false)
      Wait-For { $null -eq (Visible-Service-Item 'Duplicate') } 'click-away into native service'
      Check $true "$Mode native service click dismisses styled menu"
      (Find-Control 'Beta fixture' ([Windows.Automation.ControlType]::Button)).SetFocus()
      [Windows.Forms.SendKeys]::SendWait('+{F10}')
      Wait-For { $null -ne (Visible-Service-Item 'Duplicate') } 'keyboard service menu'
      [Windows.Forms.SendKeys]::SendWait('{END}')
      Wait-For { [Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq 'Disable' } 'End navigates to final enabled action'
      [Windows.Forms.SendKeys]::SendWait('{HOME}')
      Wait-For { [Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq 'Settings' } 'Home navigates to first action'
      [Windows.Forms.SendKeys]::SendWait('{ESC}')
      Wait-For { $null -eq (Visible-Service-Item 'Duplicate') } 'keyboard menu Escape'
      Wait-For { [Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq 'Beta fixture' } 'Escape restores invoking row focus'
      Check $true "$Mode styled service menu supports keyboard navigation and focus return"
      Open-Service-Menu
      [ChromeNative]::ShowWindow($script:Window,3) | Out-Null
      Wait-For { $null -eq (Visible-Service-Item 'Duplicate') } 'resize dismisses styled popup'
      [ChromeNative]::ShowWindow($script:Window,9) | Out-Null
      Check $true "$Mode resize cleans up the styled service menu"
      if ($Mode -eq 'unified') {
        Invoke-Control 'Beta fixture'
        Wait-For { $null -ne (Find-Control 'BETA LIFECYCLE FIXTURE') } 'loaded beta service for lifecycle explanation'
        Open-Service-Menu
        $ServiceSettings=(Visible-Service-Item 'Settings').Current.BoundingRectangle
        [ChromeNative]::ClickPoint($script:Window,[int]($ServiceSettings.Left+$ServiceSettings.Width/2),[int]($ServiceSettings.Top+$ServiceSettings.Height/2),$false)
        Invoke-Control 'Review notification settings'
        Wait-For {
          $Focused=[Windows.Automation.AutomationElement]::FocusedElement
          $Focused.Current.Name -eq 'Notifications' -and $Focused.Current.ControlType -eq [Windows.Automation.ControlType]::CheckBox
        } 'lifecycle explanation focuses the notifications setting'
        Check $true 'a loaded service explains its notification requirement and links to the real setting'
      }
      Stop-Tauridium
    }
  } catch {
    Write-Test-Diagnostics
    throw
  } finally {
    try {
      if ($script:Child -and -not $script:Child.HasExited) { Stop-Tauridium }
    } catch {
      Stop-HttpFixtureServer $Server
      $ServerErrors = Join-Path $Fixture 'server-errors.log'
      if (Test-Path -LiteralPath $ServerErrors) {
        Get-Content -LiteralPath $ServerErrors -Tail 10 | ForEach-Object { Write-Host $_ }
      }
      throw
    } finally { Stop-HttpFixtureServer $Server }
  }
}
$DesktopGuard = $null
try {
  if ($env:RUNNER_ARCH -eq 'ARM64') {
    # Suppress the first-sign-in privacy experience for this disposable CI user.
    # The guard handles a window that was already started by the runner image.
    $PrivacyPolicy = 'HKCU:\SOFTWARE\Policies\Microsoft\Windows\OOBE'
    if (-not (Test-Path -LiteralPath $PrivacyPolicy)) { New-Item -Path $PrivacyPolicy -Force | Out-Null }
    New-ItemProperty -LiteralPath $PrivacyPolicy -Name DisablePrivacyExperience -PropertyType DWord -Value 1 -Force | Out-Null
    $DesktopGuard = [ChromeNative]::GuardHostedDesktopPrompts()
  }
  Start-Tauridium
  Check-Menu-Mode $true 'older settings default to a unified title bar'
  Check-Caption
  Save-Caption-Preview 'normal'
  Check ([ChromeNative]::TopResizeTarget($script:Window)) 'top resize border stays native beside title-bar menus'
  Wait-For { $null -ne (Find-Control (Root).Current.Name ([Windows.Automation.ControlType]::Text)) } 'current title text'
  $TitleBounds=(Find-Control (Root).Current.Name ([Windows.Automation.ControlType]::Text)).Current.BoundingRectangle
  $ButtonBounds=[ChromeNative]::Title($script:Window).Buttons[3]
  $Alignment=[Math]::Abs(($TitleBounds.Top+$TitleBounds.Height/2)-(($ButtonBounds.Top+$ButtonBounds.Bottom)/2.0))
  Check ($Alignment -le (3.0*[ChromeNative]::GetDpiForWindow($script:Window)/96.0)) 'application title aligns vertically with native caption controls'
  Check-Caption-Interaction
  $OriginalOuter = Outer-Size
  Check ($null -ne (Find-Control 'Application' ([Windows.Automation.ControlType]::MenuBar))) 'accessible application menu bar exists'
  Invoke-Control 'Tauridium' ([Windows.Automation.ControlType]::MenuItem)
  Wait-For { [ChromeNative]::HasPopup($script:Child.Id) } 'native application popup'
  Check $true 'unified menu opens a real native popup'
  [Windows.Forms.SendKeys]::SendWait('{ESC}')
  Wait-For { -not [ChromeNative]::HasPopup($script:Child.Id) } 'dismissed native popup'
  Invoke-Control 'Use Tauridium without an account'
  Open-Advanced
  Test-Settings-Search
  Test-Support-Information
  $Scale = [double][ChromeNative]::GetDpiForWindow($script:Window) / 96.0
  Check ($Scale -gt 0) 'native window DPI is available'
  Check ((Find-Control 'Unified title bar' ([Windows.Automation.ControlType]::CheckBox)).Current.BoundingRectangle.Width -le (48 * $Scale)) 'Advanced toggle has bounded switch geometry'
  Toggle-Chrome $false
  Check-Menu-Mode $true 'saved classic preference does not reconstruct a live window'
  Stop-Tauridium
  $SavedWindow = (Read-Settings (Join-Path $ProfileRoot 'window-state.json')).main
  Check ($SavedWindow.outer_size -eq $true -and $SavedWindow.width -eq $OriginalOuter[0] -and $SavedWindow.height -eq $OriginalOuter[1]) 'physical outer size is stored with an explicit format marker'
  Start-Tauridium
  Check-Menu-Mode $false 'restart restores the classic native menu bar'
  $RestoredOuter = Outer-Size
  Check ($RestoredOuter[0] -eq $OriginalOuter[0] -and $RestoredOuter[1] -eq $OriginalOuter[1]) 'classic restart preserves outside dimensions'
  Check-Caption $false
  Check-Caption-Interaction $false
  Open-Advanced
  Toggle-Chrome $true
  Check-Menu-Mode $false 'saved unified preference waits for restart'
  Stop-Tauridium
  Start-Tauridium
  Check-Menu-Mode $true 'restart restores unified chrome'
  $RestoredOuter = Outer-Size
  Check ($RestoredOuter[0] -eq $OriginalOuter[0] -and $RestoredOuter[1] -eq $OriginalOuter[1]) 'unified restart preserves outside dimensions'
  Check-Caption
  Check-Caption-Interaction
  [ChromeNative]::ShowWindow($script:Window,3) | Out-Null
  Wait-For { [ChromeNative]::IsZoomed($script:Window) } 'maximized window'
  Check-Caption
  [ChromeNative]::ShowWindow($script:Window,9) | Out-Null
  Wait-For { -not [ChromeNative]::IsZoomed($script:Window) } 'restored window'
  [ChromeNative]::ShowWindow($script:Window,6) | Out-Null
  Wait-For { [ChromeNative]::IsIconic($script:Window) } 'minimized window'
  [ChromeNative]::ShowWindow($script:Window,9) | Out-Null
  Wait-For { -not [ChromeNative]::IsIconic($script:Window) } 'restored minimized window'
  Check-Caption
  Activate-Tauridium
  [Windows.Forms.SendKeys]::SendWait('{F10}')
  Wait-For { [Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq 'Tauridium' } 'F10 menu access'
  [Windows.Forms.SendKeys]::SendWait('{RIGHT}')
  Wait-For { [Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq 'Edit' } 'menu arrow navigation'
  [Windows.Forms.SendKeys]::SendWait('{ESC}')
  Check $true 'F10 and arrow navigation are accessible'
  Stop-Tauridium
  Start-Tauridium
  $RestoredOuter = Outer-Size
  Check ($RestoredOuter[0] -eq $OriginalOuter[0] -and $RestoredOuter[1] -eq $OriginalOuter[1]) 'repeated unified restart does not accumulate frame height'
  [ChromeNative]::ShowWindow($script:Window,3) | Out-Null
  Wait-For { [ChromeNative]::IsZoomed($script:Window) } 'maximized state before restart'
  Stop-Tauridium
  Start-Tauridium
  Wait-For { [ChromeNative]::IsZoomed($script:Window) } 'restored maximized state'
  Check-Caption
  [ChromeNative]::ShowWindow($script:Window,9) | Out-Null
  Wait-For { -not [ChromeNative]::IsZoomed($script:Window) } 'normal window after maximized restart'
  $RestoredOuter = Outer-Size
  Check ($RestoredOuter[0] -eq $OriginalOuter[0] -and $RestoredOuter[1] -eq $OriginalOuter[1]) 'maximized restart preserves normal outside dimensions'
  Stop-Tauridium
  Test-Service-Menus
  Test-Download-Reveal
  $Result = @{ passed=$true; checks=$script:Checks.ToArray(); privateAccountsUsed=$false; titleBarModes=@('unified-default','classic-restarted','unified-restarted') }
  [IO.File]::WriteAllText((Join-Path $Output 'result.json'),($Result | ConvertTo-Json -Depth 6),$Utf8)
  Write-Host 'Native production Windows title-bar and service-menu smoke passed.'
} catch {
  Write-Test-Diagnostics
  throw
} finally {
  if ($null -ne $DesktopGuard) {
    $DesktopGuard.Dispose()
    Write-Host "Hosted WSL prompt minimize requests: $([ChromeNative]::WslPromptRequests)"
    Write-Host "Hosted onboarding dismissals: $([ChromeNative]::OnboardingRequests)"
  }
  [ChromeNative]::SetThreadDpiAwarenessContext($PreviousDpiContext) | Out-Null
  if ($script:Child -and -not $script:Child.HasExited) {
    [ChromeNative]::PostMessageW($script:Window,0x10,[IntPtr]::Zero,[IntPtr]::Zero) | Out-Null
    if (-not $script:Child.WaitForExit(5000)) { Stop-Process -Id $script:Child.Id -Force }
  }
}
