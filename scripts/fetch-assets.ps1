$ErrorActionPreference = 'Stop'

$Root = Split-Path -Parent $PSScriptRoot
$ResDir = Join-Path $Root 'src-tauri\resources'
$ModelDir = Join-Path $ResDir 'models\multilingual-e5-small'

New-Item -ItemType Directory -Force -Path $ResDir | Out-Null
New-Item -ItemType Directory -Force -Path $ModelDir | Out-Null

function Download-IfMissing {
    param(
        [string]$Url,
        [string]$OutFile,
        [long]$MinBytes
    )
    if ((Test-Path $OutFile) -and ((Get-Item $OutFile).Length -ge $MinBytes)) {
        $sizeMB = [math]::Round((Get-Item $OutFile).Length / 1MB, 2)
        Write-Host "[skip] $OutFile already exists ($sizeMB MB)"
        return
    }
    Write-Host "[download] $Url -> $OutFile"
    $tmp = "$OutFile.part"
    if (Test-Path $tmp) { Remove-Item -Force $tmp }
    & curl.exe -L --fail --retry 3 --retry-delay 2 --progress-bar -o $tmp $Url
    if ($LASTEXITCODE -ne 0) {
        throw "curl failed ($LASTEXITCODE) for $Url"
    }
    $len = (Get-Item $tmp).Length
    if ($len -lt $MinBytes) {
        Remove-Item -Force $tmp
        throw "Downloaded file too small ($len bytes < $MinBytes): $Url"
    }
    Move-Item -Force $tmp $OutFile
    $sizeMB = [math]::Round($len / 1MB, 2)
    Write-Host "[ok] $OutFile ($sizeMB MB)"
}

# 1. PDFium Windows x64 DLL
$PdfiumDll = Join-Path $ResDir 'pdfium.dll'
if (-not ((Test-Path $PdfiumDll) -and ((Get-Item $PdfiumDll).Length -gt 1000000))) {
    $TmpTgz = Join-Path $env:TEMP 'pdfium-win-x64.tgz'
    $TmpExtract = Join-Path $env:TEMP 'pdfium-extract-nbt'
    if (Test-Path $TmpExtract) { Remove-Item -Recurse -Force $TmpExtract }
    New-Item -ItemType Directory -Force -Path $TmpExtract | Out-Null

    Download-IfMissing `
        -Url 'https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-win-x64.tgz' `
        -OutFile $TmpTgz `
        -MinBytes 1000000

    Write-Host "[extract] $TmpTgz -> $PdfiumDll"
    & tar.exe -xzf $TmpTgz -C $TmpExtract
    if ($LASTEXITCODE -ne 0) {
        throw "tar extract failed ($LASTEXITCODE)"
    }
    $ExtractedDll = Join-Path $TmpExtract 'bin\pdfium.dll'
    if (-not (Test-Path $ExtractedDll)) {
        throw "bin\pdfium.dll not found inside archive"
    }
    Copy-Item -Force $ExtractedDll $PdfiumDll
    Remove-Item -Recurse -Force $TmpExtract
    Remove-Item -Force $TmpTgz -ErrorAction SilentlyContinue
    Write-Host "[ok] $PdfiumDll ($([math]::Round((Get-Item $PdfiumDll).Length / 1MB, 2)) MB)"
} else {
    Write-Host "[skip] $PdfiumDll already exists ($([math]::Round((Get-Item $PdfiumDll).Length / 1MB, 2)) MB)"
}

# 2. Multilingual E5 Small INT8 ONNX model (~118 MB)
Download-IfMissing `
    -Url 'https://huggingface.co/Xenova/multilingual-e5-small/resolve/main/onnx/model_quantized.onnx' `
    -OutFile (Join-Path $ModelDir 'model_quantized.onnx') `
    -MinBytes 50000000

# 3. Tokenizer JSON (~17 MB)
Download-IfMissing `
    -Url 'https://huggingface.co/Xenova/multilingual-e5-small/resolve/main/tokenizer.json' `
    -OutFile (Join-Path $ModelDir 'tokenizer.json') `
    -MinBytes 5000000

Write-Host "[done] All Phase 1 native assets ready."
