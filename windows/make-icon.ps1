# Regenerates data\icons\vitrine.ico from the polygons of
# data\icons\io.github.stentnz.Vitrine.svg (keep the two in sync).
# The .ico is committed; run this only after changing the icon.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$root = Split-Path -Parent $PSScriptRoot
$out = Join-Path $root 'data\icons\vitrine.ico'

# Polygons in the SVG's 128x128 coordinate space: colour, points.
$shapes = @(
    @('#3d3846', @(10,92, 64,120, 118,92, 64,64)),
    @('#ffbe6f', @(64,12, 108,34, 64,56, 20,34)),
    @('#e66100', @(20,34, 64,56, 64,108, 20,86)),
    @('#f6a24a', @(108,34, 64,56, 64,108, 108,86))
)
$edges = @(@(64,56, 64,108), @(20,34, 64,56, 108,34))

function New-IconPng([int]$size) {
    $bmp = New-Object System.Drawing.Bitmap($size, $size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)
    $s = $size / 128.0
    $toPoints = {
        param($c)
        $pts = @()
        for ($i = 0; $i -lt $c.Count; $i += 2) { $pts += New-Object System.Drawing.PointF(($c[$i] * $s), ($c[$i + 1] * $s)) }
        , $pts
    }
    foreach ($shape in $shapes) {
        $brush = New-Object System.Drawing.SolidBrush([System.Drawing.ColorTranslator]::FromHtml($shape[0]))
        $g.FillPolygon($brush, (& $toPoints $shape[1]))
        $brush.Dispose()
    }
    if ($size -ge 32) {
        $pen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(89, 255, 255, 255), [single](2 * $s))
        $pen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
        foreach ($e in $edges) { $g.DrawLines($pen, (& $toPoints $e)) }
        $pen.Dispose()
    }
    $g.Dispose()
    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    , $ms.ToArray()
}

# ICO container with PNG-compressed entries (supported since Windows Vista).
$sizes = 16, 20, 24, 32, 40, 48, 64, 96, 128, 256
$images = $sizes | ForEach-Object { , (New-IconPng $_) }
$fs = [System.IO.File]::Create($out)
$w = New-Object System.IO.BinaryWriter($fs)
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $dim = if ($sizes[$i] -ge 256) { 0 } else { $sizes[$i] }
    $w.Write([byte]$dim); $w.Write([byte]$dim); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$images[$i].Length); $w.Write([uint32]$offset)
    $offset += $images[$i].Length
}
foreach ($img in $images) { $w.Write($img) }
$w.Close()
Write-Host "Wrote $out ($((Get-Item $out).Length) bytes)"
