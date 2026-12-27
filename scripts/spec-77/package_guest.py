"""Install one pinned candidate only in a pre-authorized disposable offline guest."""
import argparse
import os
import subprocess
import sys
from pathlib import Path

from package import version
from workload import digest, require


def powershell(script):
    ps = Path(os.environ['SYSTEMROOT']) / 'System32/WindowsPowerShell/v1.0/powershell.exe'
    prefix = "$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); "
    return subprocess.check_output([ps, '-NoProfile', '-NonInteractive', '-Command', prefix + script],
                                   timeout=30, encoding='utf8').strip()


def guest():
    # These checks complement, not replace, the operator's offline VM and empty-credential attestation.
    require(sys.getwindowsversion().build == 26300 and sys.maxsize > 2**32,
            'Use a separate x64 guest matching the authorized Windows 11 build')
    powershell(r'''
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    if ($id.Name -ne "$env:COMPUTERNAME\LLMUsageLab" -or
        [Security.Principal.WindowsPrincipal]::new($id).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Use the dedicated local, non-elevated LLMUsageLab account'
    }
    if ([Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces() |
        Where-Object { $_.OperationalStatus -eq 'Up' -and $_.NetworkInterfaceType -ne 'Loopback' }) {
        throw 'Disconnect all network adapters first'
    }
    if (Get-Process | Where-Object { $_.ProcessName -in 'llmusage-desktop','llmusage-native','llmusage' }) {
        throw 'Close all existing clients and writers first'
    }
    ''')


def candidate(setup, sha256):
    require(setup.name == f'llmusage_{version()}_x64-native.exe' and digest(setup) == sha256.lower(),
            'Candidate name or SHA-256 does not match the approved build')


def install(setup, sha256, *, expected=0):
    guest()
    candidate(setup, sha256)
    print('Unsigned test package: SmartScreen may block it. Do not disable protection.', flush=True)
    result = subprocess.run([setup, '/S'], cwd=setup.parent, timeout=120)
    require(result.returncode == expected, f'Unexpected NSIS exit: {result.returncode}, expected {expected}')
    return result.returncode


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('confirmation', choices=['isolated-guest'],
                        help='attest: approved snapshot, offline test account, empty credential stores')
    parser.add_argument('setup', type=Path)
    parser.add_argument('sha256')
    args = parser.parse_args()
    sys.exit(install(args.setup.resolve(strict=True), args.sha256))
