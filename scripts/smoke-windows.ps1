#requires -Version 7.4
param([string]$Binary = (Join-Path $PSScriptRoot '../target/release/joytext.exe'))

$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw '此测试需要 Windows 桌面会话。' }
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class JoyTextPicker {
    public delegate bool EnumProcedure(IntPtr window, IntPtr value);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, EnumProcedure callback, IntPtr value);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr window, System.Text.StringBuilder name, int length);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr window, uint msg, IntPtr wParam, string lParam);
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent, int id);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    static bool IsEdit(IntPtr window) {
        var name = new System.Text.StringBuilder(64);
        GetClassName(window, name, 64);
        return IsWindowVisible(window) && name.ToString().Equals("Edit", StringComparison.OrdinalIgnoreCase);
    }
    public static bool Choose(IntPtr dialog, string path) {
        foreach (int id in new[] { 0x47c, 0x480 }) {
            IntPtr container = GetDlgItem(dialog, id);
            if (container == IntPtr.Zero) continue;
            IntPtr edit = IsEdit(container) ? container : IntPtr.Zero;
            if (edit == IntPtr.Zero) EnumChildWindows(container, (w, arg) => {
                if (!IsEdit(w)) return true;
                edit = w;
                return false;
            }, IntPtr.Zero);
            if (edit == IntPtr.Zero) continue;
            if (SendMessage(edit, 0x000c, IntPtr.Zero, path) == IntPtr.Zero) continue;
            return PostMessage(GetDlgItem(dialog, 1), 0x00f5, IntPtr.Zero, IntPtr.Zero);
        }
        return false;
    }
}
'@
$exe = (Resolve-Path -LiteralPath $Binary).Path
$scratch = [IO.Directory]::CreateTempSubdirectory('joytext-smoke-').FullName
$profileDir = Join-Path $scratch 'config'
$sample = Join-Path $scratch 'sample.txt'
$null = New-Item -ItemType Directory -Path $profileDir
[IO.File]::WriteAllText((Join-Path $profileDir 'settings.json'), '{"language":"zh-Hans"}')
[IO.File]::WriteAllText($sample, "原始记录一行中有两个记录。")

function Wait-For([scriptblock]$Check, [string]$Description) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        $found = & $Check
        if ($found) { return $found }
        if ($editor.HasExited) { throw "编辑器提前退出，等待 $Description" }
        Start-Sleep -Milliseconds 40
    } while ($timer.Elapsed.TotalSeconds -lt 8)
    throw "等待超时：$Description"
}

function Find-Widget([string]$Label) {
    $condition = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $Label)
    Wait-For { $window.FindFirst([Windows.Automation.TreeScope]::Descendants, $condition) } $Label
}

function Invoke-Button([string]$Label) {
    (Find-Widget $Label).GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}

function Set-Field([string]$Label, [string]$Value) {
    (Find-Widget $Label).GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue($Value)
}

function Choose-File([string]$Path) {
    $element = [Windows.Automation.AutomationElement]
    $scope = [Windows.Automation.TreeScope]::Descendants
    $title = [Windows.Automation.PropertyCondition]::new($element::NameProperty, '打开文本文件')
    $process = [Windows.Automation.PropertyCondition]::new($element::ProcessIdProperty, $editor.Id)
    $picker = Wait-For {
        $child = $window.FindFirst($scope, $title)
        if ($child) { return $child }
        $element::RootElement.FindFirst([Windows.Automation.TreeScope]::Children, [Windows.Automation.AndCondition]::new($process, $title))
    } '系统文件对话框'
    # CPUI uses the Win32 common file dialog. edt1 and cmb13 are its filename controls.
    $handle = [IntPtr]$picker.Current.NativeWindowHandle
    $null = Wait-For { [JoyTextPicker]::Choose($handle, $Path) } '文件名输入框'
}

$editor = $null
try {
    $editor = Start-Process -FilePath $exe -WorkingDirectory $scratch -WindowStyle Hidden -Environment @{ JOYTEXT_CONFIG_DIR = $profileDir } -PassThru
    $null = Wait-For { $editor.Refresh(); $editor.MainWindowTitle.Contains('未命名') } '编辑器窗口'
    $window = [Windows.Automation.AutomationElement]::FromHandle($editor.MainWindowHandle)
    Invoke-Button '打开文件'
    Choose-File $sample
    $null = Wait-For { $editor.Refresh(); $editor.MainWindowTitle -like '*sample.txt*' } '打开示例文件'
    Invoke-Button '查找'
    Invoke-Button '展开替换'
    Set-Field '查找内容' '记录'
    Set-Field '替换为' '条目'
    Invoke-Button '全部替换'
    $null = Wait-For { $editor.Refresh(); $editor.MainWindowTitle.Contains('●') } '未保存标记'
    Invoke-Button '保存文件'
    $null = Wait-For { [IO.File]::ReadAllText($sample) -eq '原始条目一行中有两个条目。' } '验证保存字节'
    $null = Wait-For { $editor.Refresh(); !$editor.MainWindowTitle.Contains('●') } '保存点'
    $null = $editor.CloseMainWindow()
    if (!$editor.WaitForExit(4000) -or $editor.ExitCode -ne 0) { throw '原生窗口关闭失败。' }
    '通过：Windows 原生窗口打开文件、两处替换、保存内容核对及关闭。'
} finally {
    if ($null -ne $editor) {
        if (!$editor.HasExited) { $editor.Kill(); $editor.WaitForExit() }
        $editor.Dispose()
    }
    [IO.File]::Delete($sample)
    if ([IO.Directory]::Exists($profileDir)) {
        [IO.File]::Delete((Join-Path $profileDir 'settings.json'))
        [IO.Directory]::Delete($profileDir)
    }
    [IO.Directory]::Delete($scratch)
}
