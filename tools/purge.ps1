# Purges Windows' standby list, so the next read of any file comes from the disk: the cold-cache step of the reader sweeps
# (0268efdd:docs/plans/ADAPTIVE_READERS_PLAN.md, Verification). It is machine-wide: every process loses its cached pages.
#
# It needs an elevated shell (SeProfileSingleProcessPrivilege). Without one it fails, and so does any NTSTATUS other
# than success: the script exits with 1 and prints the status, so a sweep never counts a run whose cache was not purged.
#
# Usage (from an elevated PowerShell): pwsh -NoProfile -File tools\purge.ps1

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$source = @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class StandbyPurge
{
    [StructLayout(LayoutKind.Sequential)]
    struct LUID { public uint LowPart; public int HighPart; }

    [StructLayout(LayoutKind.Sequential)]
    struct LUID_AND_ATTRIBUTES { public LUID Luid; public uint Attributes; }

    [StructLayout(LayoutKind.Sequential)]
    struct TOKEN_PRIVILEGES { public uint Count; public LUID_AND_ATTRIBUTES Privilege; }

    const uint TOKEN_ADJUST_PRIVILEGES = 0x20;
    const uint TOKEN_QUERY = 0x8;
    const uint SE_PRIVILEGE_ENABLED = 0x2;
    const int ERROR_NOT_ALL_ASSIGNED = 1300;
    const int SystemMemoryListInformation = 80;
    const int MemoryPurgeStandbyList = 4;

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);

    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool LookupPrivilegeValue(string system, string name, out LUID luid);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool AdjustTokenPrivileges(IntPtr token, bool disableAll, ref TOKEN_PRIVILEGES state, uint length, IntPtr previous, IntPtr returnLength);

    [DllImport("kernel32.dll")]
    static extern IntPtr GetCurrentProcess();

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool CloseHandle(IntPtr handle);

    [DllImport("ntdll.dll")]
    static extern uint NtSetSystemInformation(int infoClass, ref int info, int length);

    // The NTSTATUS of the purge: 0 is success.
    public static uint Purge()
    {
        IntPtr token;
        if (!OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, out token))
            throw new Win32Exception(Marshal.GetLastWin32Error());
        try
        {
            LUID luid;
            if (!LookupPrivilegeValue(null, "SeProfileSingleProcessPrivilege", out luid))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            var state = new TOKEN_PRIVILEGES
            {
                Count = 1,
                Privilege = new LUID_AND_ATTRIBUTES { Luid = luid, Attributes = SE_PRIVILEGE_ENABLED },
            };
            if (!AdjustTokenPrivileges(token, false, ref state, 0, IntPtr.Zero, IntPtr.Zero))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            // Success with the privilege not held is still a failure to enable it.
            int error = Marshal.GetLastWin32Error();
            if (error == ERROR_NOT_ALL_ASSIGNED)
                throw new Win32Exception(error, "SeProfileSingleProcessPrivilege is not held: run from an elevated shell");

            int command = MemoryPurgeStandbyList;
            return NtSetSystemInformation(SystemMemoryListInformation, ref command, sizeof(int));
        }
        finally
        {
            CloseHandle(token);
        }
    }
}
'@

Add-Type -TypeDefinition $source

$principal = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Warning 'This shell is not elevated; the purge will be refused.'
}

try {
    $status = [StandbyPurge]::Purge()
} catch {
    Write-Error ('purge not run: ' + $_.Exception.Message)
    exit 1
}

if ($status -ne 0) {
    Write-Error ('standby list purge failed: NTSTATUS 0x{0:X8}' -f $status)
    exit 1
}

Write-Output ('standby list purged at {0:HH:mm:ss}' -f (Get-Date))
exit 0
