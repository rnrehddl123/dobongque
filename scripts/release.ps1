# 나눠 줄 파일을 dist\release에 만든다. PowerShell 7에서 실행한다.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot\..
$out = "$PWD\dist\release"
$cargo = $env:CARGO_HOME ? $env:CARGO_HOME : "$env:USERPROFILE\.cargo"
# 오류 메시지에 소스 경로가 들어가므로 이 PC의 폴더 이름을 지운다. 이 변수를 쓰면 .cargo\config.toml의 것은 무시된다.
$flags = '-C', 'target-feature=+crt-static', '--remap-path-prefix', "$cargo=cargo", '--remap-path-prefix', "$PWD=dobongque"
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
try { cargo build --release --locked -p homework-widget -p homework-cli } finally { Remove-Item Env:CARGO_ENCODED_RUSTFLAGS }
if ($LASTEXITCODE) { throw "빌드 실패 ($LASTEXITCODE)" }
foreach ($name in 'HomeworkWidget.exe', 'hw.exe') {
    $leaks = @(& "$PSScriptRoot\leaks.ps1" "target\release\$name")
    if ($leaks) { throw "$name 안에 '$($leaks -join "', '")'가 있습니다. 나눠 주지 마세요." }
}
$version = (Get-Item target\release\HomeworkWidget.exe).VersionInfo.ProductVersion
if (Test-Path $out) { Remove-Item -Recurse $out }
$null = New-Item -ItemType Directory $out
Copy-Item target\release\HomeworkWidget.exe "$out\HomeworkWidget-$version.exe"
Copy-Item target\release\hw.exe, LICENSE, THIRD-PARTY-NOTICES.txt $out
Get-ChildItem $out\*.exe | ForEach-Object { '{0}  {1:n1} MB  SHA-256 {2}' -f $_.Name, ($_.Length / 1MB), (Get-FileHash $_).Hash.ToLower() }
