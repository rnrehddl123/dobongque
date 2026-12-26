# 나눠 줄 실행 파일에 이 PC의 이름이나 폴더가 들어 있는지 보고, 찾은 것을 돌려준다.
# 대소문자와 빗금의 방향이 달라도, UTF-8이든 UTF-16이든 찾는다.
param([Parameter(Mandatory)][string]$File, [string[]]$Words = @($env:USERPROFILE, (Split-Path $PSScriptRoot), $env:USERNAME))
$ErrorActionPreference = 'Stop'
$bytes = [IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $File).ProviderPath)
$latin = [Text.Encoding]::Latin1.GetString($bytes)
# UTF-16 글자는 홀수 자리에서도 시작할 수 있다.
$wide = @([Text.Encoding]::Unicode.GetString($bytes); if ($bytes.Length) { [Text.Encoding]::Unicode.GetString($bytes, 1, $bytes.Length - 1) })
# 짧은 이름은 다른 낱말에 우연히 들어 있을 수 있어 보지 않는다.
foreach ($word in $Words | Where-Object { $_ -and $_.Length -ge 5 } | Sort-Object -Unique) {
    $forms = $word, $word.Replace('\', '/'), $word.Replace('\', '\\') | Sort-Object -Unique
    $found = $forms | Where-Object {
        $form = $_
        $latin.Contains([Text.Encoding]::Latin1.GetString([Text.Encoding]::UTF8.GetBytes($form)), 'OrdinalIgnoreCase') -or
            ($wide | Where-Object { $_.Contains($form, 'OrdinalIgnoreCase') })
    }
    if ($found) { $word }
}
