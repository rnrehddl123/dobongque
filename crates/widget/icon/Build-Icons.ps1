# 이 폴더의 SVG로 위젯의 widget.ico와 웹의 app-*.png를 만든다. PowerShell 7과 Edge가 필요하다.
# app.svg는 큰 크기, small.svg는 24화소 이하, maskable.svg는 휴대폰이 모서리를 잘라 내는 홈 화면용이다.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$root = (Resolve-Path "$PSScriptRoot\..\..\..").Path
$edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
$work = Join-Path ([IO.Path]::GetTempPath()) "dobongque-icons-$PID"
$null = New-Item -ItemType Directory $work

$ico = 16, 20, 24, 32, 40, 48, 64, 256
$jobs = @($ico | ForEach-Object { @{ size = $_; svg = $_ -le 24 ? 'small' : 'app' } })
$jobs += @{ size = 192; svg = 'app'; to = "$root\web\app-192.png" }
$jobs += @{ size = 512; svg = 'app'; to = "$root\web\app-512.png" }
$jobs += @{ size = 512; svg = 'maskable'; to = "$root\web\app-maskable.png" }

# 한 장에 세로로 늘어놓고 한 번만 찍는다. 작은 창으로 여러 번 찍으면 Edge가 창 크기를 늘려 버린다.
$y = 0
$images = foreach ($job in $jobs) {
    $job.y = $y
    $y += $job.size + 8
    $url = ([uri](Join-Path $PSScriptRoot "$($job.svg).svg")).AbsoluteUri
    "<img src='$url' style='position:absolute;left:0;top:$($job.y)px;width:$($job.size)px;height:$($job.size)px'>"
}
try {
    [IO.File]::WriteAllText("$work\sheet.html", "<body style='margin:0'>$images")
    $arguments = '--headless=new', '--disable-gpu', '--hide-scrollbars', '--force-device-scale-factor=1',
        '--default-background-color=00000000', "--user-data-dir=$work\profile", "--window-size=600,$($y + 200)",
        "--screenshot=$work\sheet.png", ([uri]"$work\sheet.html").AbsoluteUri
    Start-Process $edge -ArgumentList $arguments -Wait
    $sheet = [Drawing.Bitmap]::new("$work\sheet.png")
    try {
        foreach ($job in $jobs) {
            $area = [Drawing.Rectangle]::new(0, $job.y, $job.size, $job.size)
            $job.image = $sheet.Clone($area, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
            $memory = [IO.MemoryStream]::new()
            $job.image.Save($memory, [Drawing.Imaging.ImageFormat]::Png)
            $job.png = $memory.ToArray()
            if ($job.to) { [IO.File]::WriteAllBytes($job.to, $job.png) }
        }
    } finally { $sheet.Dispose() }
} finally { Remove-Item $work -Recurse -Force -ErrorAction Ignore }

# 256은 PNG로, 나머지는 어디서나 읽히는 32비트 비트맵으로 넣는다.
$entries = [Collections.Generic.List[byte[]]]::new()
foreach ($job in $jobs | Where-Object { !$_.to }) {
    $n = $job.size
    if ($n -eq 256) { $entries.Add($job.png); continue }
    $memory = [IO.MemoryStream]::new()
    $out = [IO.BinaryWriter]::new($memory)
    $mask = [int][Math]::Ceiling($n / 32) * 4 * $n
    $out.Write([int]40); $out.Write([int]$n); $out.Write([int]($n * 2)); $out.Write([int16]1); $out.Write([int16]32)
    $out.Write([int]0); $out.Write([int]($n * $n * 4 + $mask))
    1..4 | ForEach-Object { $out.Write([int]0) }
    for ($row = $n - 1; $row -ge 0; $row--) {
        for ($x = 0; $x -lt $n; $x++) { $out.Write([int]$job.image.GetPixel($x, $row).ToArgb()) }
    }
    $out.Write([byte[]]::new($mask))
    $entries.Add($memory.ToArray())
}
$memory = [IO.MemoryStream]::new()
$out = [IO.BinaryWriter]::new($memory)
$out.Write([int16]0); $out.Write([int16]1); $out.Write([int16]$ico.Count)
$at = 6 + 16 * $ico.Count
for ($i = 0; $i -lt $ico.Count; $i++) {
    $side = [byte]($ico[$i] % 256)
    $out.Write($side); $out.Write($side); $out.Write([int16]0); $out.Write([int16]1); $out.Write([int16]32)
    $out.Write([int]$entries[$i].Length); $out.Write([int]$at)
    $at += $entries[$i].Length
}
foreach ($entry in $entries) { $out.Write($entry) }
[IO.File]::WriteAllBytes("$root\crates\widget\widget.ico", $memory.ToArray())
