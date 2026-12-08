param(
    [string]$PreviewOut = ""
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$Root = Split-Path -Parent $PSScriptRoot
$IconsDir = Join-Path $Root "src-tauri\icons"
New-Item -ItemType Directory -Force -Path $IconsDir | Out-Null

function New-RoundedRectPath {
    param([float]$X, [float]$Y, [float]$W, [float]$H, [float]$R)
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $R * 2.0
    $path.AddArc($X, $Y, $d, $d, 180, 90)
    $path.AddArc($X + $W - $d, $Y, $d, $d, 270, 90)
    $path.AddArc($X + $W - $d, $Y + $H - $d, $d, $d, 0, 90)
    $path.AddArc($X, $Y + $H - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    return $path
}

function New-MarkerBarrelPath {
    param([float]$X, [float]$Y, [float]$W, [float]$H, [float]$RLeft, [float]$RRight)
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $dL = $RLeft * 2.0
    $dR = $RRight * 2.0
    $path.AddArc($X, $Y, $dL, $dL, 180, 90)
    $path.AddArc($X + $W - $dR, $Y, $dR, $dR, 270, 90)
    $path.AddArc($X + $W - $dR, $Y + $H - $dR, $dR, $dR, 0, 90)
    $path.AddArc($X, $Y + $H - $dL, $dL, $dL, 90, 90)
    $path.CloseFigure()
    return $path
}

function Render-IconMaster {
    param([bool]$SmallVariant)

    $S = 2048.0
    $bmp = New-Object System.Drawing.Bitmap(2048, 2048, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)

    $scale = 2.0 # 1024 -> 2048 supersampled space
    $pad = if ($SmallVariant) { 32.0 * $scale } else { 48.0 * $scale }
    $boxW = $S - $pad * 2.0
    $radius = if ($SmallVariant) { 236.0 * $scale } else { 224.0 * $scale }

    # 1. Minimalist deep charcoal-navy rounded square tile
    $bgPath = New-RoundedRectPath -X $pad -Y $pad -W $boxW -H $boxW -R $radius
    $bgBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        (New-Object System.Drawing.PointF((100.0 * $scale), (60.0 * $scale))),
        (New-Object System.Drawing.PointF((920.0 * $scale), (960.0 * $scale))),
        [System.Drawing.Color]::FromArgb(255, 30, 41, 59),
        [System.Drawing.Color]::FromArgb(255, 11, 17, 32)
    )
    $bgBrush.WrapMode = [System.Drawing.Drawing2D.WrapMode]::TileFlipXY
    $g.FillPath($bgBrush, $bgPath)

    # 2. Coral-orange-red highlight stroke (subtle upward arc across bottom)
    $strokePath = New-Object System.Drawing.Drawing2D.GraphicsPath
    $strokePath.AddBezier(
        (New-Object System.Drawing.PointF((216.0 * $scale), (774.0 * $scale))),
        (New-Object System.Drawing.PointF((410.0 * $scale), (742.0 * $scale))),
        (New-Object System.Drawing.PointF((614.0 * $scale), (742.0 * $scale))),
        (New-Object System.Drawing.PointF((808.0 * $scale), (774.0 * $scale)))
    )
    $strokeW = if ($SmallVariant) { 104.0 * $scale } else { 82.0 * $scale }
    $strokeBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        (New-Object System.Drawing.PointF((200.0 * $scale), (760.0 * $scale))),
        (New-Object System.Drawing.PointF((824.0 * $scale), (760.0 * $scale))),
        [System.Drawing.Color]::FromArgb(255, 244, 63, 94),
        [System.Drawing.Color]::FromArgb(255, 251, 146, 60)
    )
    $strokeBrush.WrapMode = [System.Drawing.Drawing2D.WrapMode]::TileFlipXY
    $strokePen = New-Object System.Drawing.Pen($strokeBrush, [float]$strokeW)
    $strokePen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
    $strokePen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
    $g.DrawPath($strokePen, $strokePath)

    # 3. 45-degree angled crisp pure-white marker (barrel + gap + horizontal-edge chisel nib)
    $gState = $g.Save()
    $g.TranslateTransform([float](540.0 * $scale), [float](462.0 * $scale))
    $g.RotateTransform(-45.0)

    $h = if ($SmallVariant) { 94.0 * $scale } else { 80.0 * $scale }
    $rLeft = 14.0 * $scale
    $rRight = if ($SmallVariant) { 74.0 * $scale } else { 64.0 * $scale }
    $barrelPath = New-MarkerBarrelPath -X (-108.0 * $scale) -Y (-$h) -W (404.0 * $scale) -H ($h * 2.0) -RLeft $rLeft -RRight $rRight

    $markerBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        (New-Object System.Drawing.PointF(0.0, (-$h))),
        (New-Object System.Drawing.PointF(0.0, ($h))),
        [System.Drawing.Color]::FromArgb(255, 255, 255, 255),
        [System.Drawing.Color]::FromArgb(255, 226, 232, 240)
    )
    $markerBrush.WrapMode = [System.Drawing.Drawing2D.WrapMode]::TileFlipXY
    $g.FillPath($markerBrush, $barrelPath)

    $nibBackX = if ($SmallVariant) { -156.0 * $scale } else { -150.0 * $scale }
    $nibPath = New-Object System.Drawing.Drawing2D.GraphicsPath
    $nibPoints = @(
        (New-Object System.Drawing.PointF($nibBackX, (-$h))),
        (New-Object System.Drawing.PointF($nibBackX, $h)),
        (New-Object System.Drawing.PointF((-250.0 * $scale), (34.0 * $scale))),
        (New-Object System.Drawing.PointF((-312.0 * $scale), (-28.0 * $scale)))
    )
    $nibPath.AddPolygon($nibPoints)
    $nibBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 248, 250, 252))
    $g.FillPath($nibBrush, $nibPath)

    $nibBrush.Dispose(); $nibPath.Dispose()
    $markerBrush.Dispose(); $barrelPath.Dispose()
    $g.Restore($gState)

    $strokePen.Dispose(); $strokeBrush.Dispose(); $strokePath.Dispose()
    $bgBrush.Dispose(); $bgPath.Dispose()
    $g.Dispose()
    return $bmp
}

function Resize-ToPngBytes {
    param([System.Drawing.Bitmap]$Src, [int]$Size)
    $dst = New-Object System.Drawing.Bitmap($Size, $Size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($dst)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)
    $g.DrawImage($Src, 0, 0, $Size, $Size)
    $g.Dispose()

    $ms = New-Object System.IO.MemoryStream
    $dst.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $dst.Dispose()
    return $ms.ToArray()
}

function Resize-ToDibIcoBytes {
    param([System.Drawing.Bitmap]$Src, [int]$Size)
    $dst = New-Object System.Drawing.Bitmap($Size, $Size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($dst)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)
    $g.DrawImage($Src, 0, 0, $Size, $Size)
    $g.Dispose()

    $rect = New-Object System.Drawing.Rectangle(0, 0, $Size, $Size)
    $bd = $dst.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $rawLen = [Math]::Abs($bd.Stride) * $Size
    $raw = New-Object byte[] $rawLen
    [System.Runtime.InteropServices.Marshal]::Copy($bd.Scan0, $raw, 0, $rawLen)
    $stride = $bd.Stride
    $dst.UnlockBits($bd)
    $dst.Dispose()

    $andRowBytes = [int]([Math]::Ceiling($Size / 32.0) * 4)
    $xorSize = $Size * $Size * 4
    $andSize = $andRowBytes * $Size

    $ms = New-Object System.IO.MemoryStream
    $bw = New-Object System.IO.BinaryWriter($ms)
    # BITMAPINFOHEADER (40 bytes)
    $bw.Write([uint32]40)                 # biSize
    $bw.Write([int32]$Size)               # biWidth
    $bw.Write([int32]($Size * 2))         # biHeight (XOR + AND)
    $bw.Write([uint16]1)                  # biPlanes
    $bw.Write([uint16]32)                 # biBitCount
    $bw.Write([uint32]0)                  # biCompression = BI_RGB
    $bw.Write([uint32]($xorSize + $andSize)) # biSizeImage
    $bw.Write([int32]0)                   # biXPelsPerMeter
    $bw.Write([int32]0)                   # biYPelsPerMeter
    $bw.Write([uint32]0)                  # biClrUsed
    $bw.Write([uint32]0)                  # biClrImportant

    # Bottom-up 32-bit BGRA XOR mask
    $rowBytes = $Size * 4
    for ($y = $Size - 1; $y -ge 0; $y--) {
        $srcOffset = $y * $stride
        $bw.Write($raw, $srcOffset, $rowBytes)
    }

    # Bottom-up 1-bit AND mask (set bit = transparent where alpha == 0)
    $andRow = New-Object byte[] $andRowBytes
    for ($y = $Size - 1; $y -ge 0; $y--) {
        [Array]::Clear($andRow, 0, $andRowBytes)
        $rowStart = $y * $stride
        for ($x = 0; $x -lt $Size; $x++) {
            $alpha = $raw[$rowStart + $x * 4 + 3]
            if ($alpha -eq 0) {
                $byteIdx = [int][Math]::Floor($x / 8)
                $bitMask = [byte](1 -shl (7 - ($x % 8)))
                $andRow[$byteIdx] = $andRow[$byteIdx] -bor $bitMask
            }
        }
        $bw.Write($andRow, 0, $andRowBytes)
    }

    $bw.Flush()
    $out = $ms.ToArray()
    $bw.Dispose(); $ms.Dispose()
    return $out
}

$masterFull = Render-IconMaster -SmallVariant $false
$masterSmall = Render-IconMaster -SmallVariant $true

$pngMap = @{}
foreach ($sz in @(16, 24, 32)) {
    $pngMap[$sz] = Resize-ToPngBytes -Src $masterSmall -Size $sz
}
foreach ($sz in @(48, 64, 128, 256, 512, 1024)) {
    $pngMap[$sz] = Resize-ToPngBytes -Src $masterFull -Size $sz
}

[System.IO.File]::WriteAllBytes((Join-Path $IconsDir "32x32.png"), $pngMap[32])
[System.IO.File]::WriteAllBytes((Join-Path $IconsDir "128x128.png"), $pngMap[128])
[System.IO.File]::WriteAllBytes((Join-Path $IconsDir "128x128@2x.png"), $pngMap[256])
[System.IO.File]::WriteAllBytes((Join-Path $IconsDir "icon.png"), $pngMap[512])

# Build 7-layer hybrid ICO: 16-128px as uncompressed 32-bit BGRA DIB + 256px as PNG
$icoPayloadMap = @{}
foreach ($sz in @(16, 24, 32)) {
    $icoPayloadMap[$sz] = Resize-ToDibIcoBytes -Src $masterSmall -Size $sz
}
foreach ($sz in @(48, 64, 128)) {
    $icoPayloadMap[$sz] = Resize-ToDibIcoBytes -Src $masterFull -Size $sz
}
$icoPayloadMap[256] = $pngMap[256]

$icoSizes = @(16, 24, 32, 48, 64, 128, 256)
$icoMs = New-Object System.IO.MemoryStream
$bw = New-Object System.IO.BinaryWriter($icoMs)
$bw.Write([uint16]0) # reserved
$bw.Write([uint16]1) # type = ICO
$bw.Write([uint16]$icoSizes.Count)

$offset = 6 + 16 * $icoSizes.Count
foreach ($sz in $icoSizes) {
    $bytes = $icoPayloadMap[$sz]
    $dimByte = if ($sz -ge 256) { [byte]0 } else { [byte]$sz }
    $bw.Write($dimByte)
    $bw.Write($dimByte)
    $bw.Write([byte]0) # color count
    $bw.Write([byte]0) # reserved
    $bw.Write([uint16]1) # planes
    $bw.Write([uint16]32) # bpp
    $bw.Write([uint32]$bytes.Length)
    $bw.Write([uint32]$offset)
    $offset += $bytes.Length
}
foreach ($sz in $icoSizes) {
    [byte[]]$bytes = $icoPayloadMap[$sz]
    $bw.Write($bytes, 0, $bytes.Length)
}
$bw.Flush()
[System.IO.File]::WriteAllBytes((Join-Path $IconsDir "icon.ico"), $icoMs.ToArray())
$bw.Dispose(); $icoMs.Dispose()

function Write-BigEndianUInt32 {
    param([System.IO.BinaryWriter]$Writer, [uint32]$Value)
    $Writer.Write([byte](($Value -shr 24) -band 0xFF))
    $Writer.Write([byte](($Value -shr 16) -band 0xFF))
    $Writer.Write([byte](($Value -shr 8) -band 0xFF))
    $Writer.Write([byte]($Value -band 0xFF))
}

function Write-IcnsFile {
    param([string]$OutPath, [hashtable]$PngBySize)

    $chunks = @(
        @{ Type = "icp4"; Size = 16 },
        @{ Type = "icp5"; Size = 32 },
        @{ Type = "icp6"; Size = 64 },
        @{ Type = "ic07"; Size = 128 },
        @{ Type = "ic08"; Size = 256 },
        @{ Type = "ic09"; Size = 512 },
        @{ Type = "ic10"; Size = 1024 },
        @{ Type = "ic11"; Size = 32 },
        @{ Type = "ic12"; Size = 64 },
        @{ Type = "ic13"; Size = 256 },
        @{ Type = "ic14"; Size = 512 }
    )

    [uint32]$totalLen = 8
    foreach ($chunk in $chunks) {
        [byte[]]$payload = $PngBySize[$chunk.Size]
        $totalLen += [uint32](8 + $payload.Length)
    }

    $ms = New-Object System.IO.MemoryStream
    $writer = New-Object System.IO.BinaryWriter($ms)
    $writer.Write([System.Text.Encoding]::ASCII.GetBytes("icns"))
    Write-BigEndianUInt32 -Writer $writer -Value $totalLen

    foreach ($chunk in $chunks) {
        [byte[]]$payload = $PngBySize[$chunk.Size]
        $writer.Write([System.Text.Encoding]::ASCII.GetBytes($chunk.Type))
        Write-BigEndianUInt32 -Writer $writer -Value ([uint32](8 + $payload.Length))
        $writer.Write($payload, 0, $payload.Length)
    }

    $writer.Flush()
    [System.IO.File]::WriteAllBytes($OutPath, $ms.ToArray())
    $writer.Dispose(); $ms.Dispose()
}

Write-IcnsFile -OutPath (Join-Path $IconsDir "icon.icns") -PngBySize $pngMap

if (-not [string]::IsNullOrWhiteSpace($PreviewOut)) {
    $pDir = Split-Path -Parent $PreviewOut
    New-Item -ItemType Directory -Force -Path $pDir | Out-Null
    $sheet = New-Object System.Drawing.Bitmap(920, 440, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $sg = [System.Drawing.Graphics]::FromImage($sheet)
    $sg.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $sg.FillRectangle((New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 24, 24, 27))), 0, 0, 460, 440)
    $sg.FillRectangle((New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 241, 245, 249))), 460, 0, 460, 440)

    foreach ($halfX in @(0, 460)) {
        $sg.DrawImage($masterFull, $halfX + 28, 36, 256, 256)
        $sg.DrawImage($masterFull, $halfX + 312, 36, 64, 64)
        $sg.DrawImage($masterSmall, $halfX + 312, 124, 32, 32)
        $sg.DrawImage($masterSmall, $halfX + 364, 124, 24, 24)
        $sg.DrawImage($masterSmall, $halfX + 404, 124, 16, 16)
    }
    $sg.Dispose()
    $sheet.Save($PreviewOut, [System.Drawing.Imaging.ImageFormat]::Png)
    $sheet.Dispose()
}

$masterFull.Dispose()
$masterSmall.Dispose()
Write-Host "Icons generated successfully in $IconsDir"
