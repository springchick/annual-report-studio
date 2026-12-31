param(
    [string]$BaseUrl = "http://127.0.0.1:8787",
    [string]$Notes = "年报通 v0.3.6：`n- 修复紫金矿业等 11 只热门标的无法拉取巨潮年报/公告：修正内置 orgId 并在启动时自动修复已有本地数据库（紫金矿业、中国平安、美的集团、中国神华、宁德时代、比亚迪、海天味业、工商银行、农业银行、中国中免、海康威视）`n- 巨潮 orgId 在线自愈机制：当缓存 orgId 查不到报告时自动向巨潮在线重查并写回 SQLite，彻底避免后续标的空列表`n- 兼容非标准年报标题（如紫金矿业「2024年年报报告」）并自动过滤 H股市场公告/海外监管公告噪声",
    [string]$KeyPath = ".updater-keys\nianbaotong.key",
    [string]$KeyPassword = "",
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'

$Root = Split-Path -Parent $PSScriptRoot
Push-Location $Root
try {
    $Pkg = Get-Content (Join-Path $Root 'package.json') -Raw | ConvertFrom-Json
    $Version = $Pkg.version
    $OutDir = Join-Path $Root 'dist-update'
    $InstallerDir = Join-Path $Root 'dist-installer'
    $FullKeyPath = if ([System.IO.Path]::IsPathRooted($KeyPath)) { $KeyPath } else { Join-Path $Root $KeyPath }

    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    New-Item -ItemType Directory -Force -Path $InstallerDir | Out-Null

    if (-not (Test-Path $FullKeyPath)) {
        Write-Host "[warn] 未找到签名私钥：$FullKeyPath" -ForegroundColor Yellow
        Write-Host "请先运行：pnpm tauri signer generate --ci -w .updater-keys\nianbaotong.key"
        Write-Host "并将生成的 .pub 公钥写入 src-tauri\tauri.conf.json -> plugins.updater.pubkey"
        exit 1
    }

    if (-not $SkipBuild) {
        Write-Host "[1/4] 构建 nbt-mcp (release) 并同步资源..."
        cargo build --release -p nbt-mcp
        if ($LASTEXITCODE -ne 0) { throw "cargo build nbt-mcp failed" }
        Copy-Item -Force (Join-Path $Root 'target\release\nianbaotong-mcp.exe') (Join-Path $Root 'src-tauri\resources\nianbaotong-mcp.exe')

        Write-Host "[2/4] 使用 minisign 私钥构建签名 NSIS 更新产物 (v$Version)..."
        $CleanBaseForBuild = $BaseUrl.TrimEnd('/')
        $env:TAURI_SIGNING_PRIVATE_KEY = (Get-Content -Raw $FullKeyPath).Trim()
        $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $KeyPassword
        $env:NBT_UPDATER_ENDPOINT = "$CleanBaseForBuild/latest.json"
        try {
            pnpm tauri build --bundles nsis --config src-tauri/tauri.updater.conf.json
            if ($LASTEXITCODE -ne 0) { throw "tauri build with updater artifacts failed" }
        }
        finally {
            Remove-Item Env:\TAURI_SIGNING_PRIVATE_KEY -ErrorAction SilentlyContinue
            Remove-Item Env:\TAURI_SIGNING_PRIVATE_KEY_PASSWORD -ErrorAction SilentlyContinue
            Remove-Item Env:\NBT_UPDATER_ENDPOINT -ErrorAction SilentlyContinue
        }
    }

    Write-Host "[3/4] 收集安装包与 .sig 签名文件..."
    $NsisDir = Join-Path $Root 'target\release\bundle\nsis'
    $SetupFile = Get-ChildItem -Path $NsisDir -Filter "*_${Version}_x64-setup.exe" | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (-not $SetupFile) {
        $SetupFile = Get-ChildItem -Path $NsisDir -Filter "*-setup.exe" | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    }
    if (-not $SetupFile) {
        throw "未在 $NsisDir 找到 NSIS 安装包产物"
    }

    $SigPath = "$($SetupFile.FullName).sig"
    if (-not (Test-Path $SigPath)) {
        $RawKey = (Get-Content -Raw $FullKeyPath).Trim()
        $env:TAURI_SIGNING_PRIVATE_KEY = $RawKey
        $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $KeyPassword
        try {
            Write-Host "[info] 未发现预生成 .sig，调用 tauri signer sign 补充签名..."
            pnpm tauri signer sign $SetupFile.FullName
            if ($LASTEXITCODE -ne 0) { throw "tauri signer sign failed" }
        }
        finally {
            Remove-Item Env:\TAURI_SIGNING_PRIVATE_KEY -ErrorAction SilentlyContinue
            Remove-Item Env:\TAURI_SIGNING_PRIVATE_KEY_PASSWORD -ErrorAction SilentlyContinue
        }
    }

    $AssetName = "nianbaotong_${Version}_x64-setup.exe"
    $DestExe = Join-Path $OutDir $AssetName
    $DestSig = Join-Path $OutDir "$AssetName.sig"
    Copy-Item -Force $SetupFile.FullName $DestExe
    Copy-Item -Force $SigPath $DestSig
    Copy-Item -Force $SetupFile.FullName (Join-Path $InstallerDir '年报通-Setup.exe')

    $Signature = (Get-Content -Raw $DestSig).Trim()
    $CleanBase = $BaseUrl.TrimEnd('/')
    $PubDate = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")

    $Manifest = [ordered]@{
        version   = $Version
        notes     = $Notes
        pub_date  = $PubDate
        platforms = [ordered]@{
            "windows-x86_64" = [ordered]@{
                signature = $Signature
                url       = "$CleanBase/$AssetName"
            }
        }
    }

    Write-Host "[4/4] 生成 latest.json -> $OutDir\latest.json"
    $ManifestPath = Join-Path $OutDir 'latest.json'
    $JsonText = $Manifest | ConvertTo-Json -Depth 6
    [System.IO.File]::WriteAllText($ManifestPath, $JsonText, [System.Text.UTF8Encoding]::new($false))

    Write-Host ""
    Write-Host "[done] 签名更新产物已就绪：" -ForegroundColor Green
    Write-Host "  - 安装包：$DestExe"
    Write-Host "  - 签名文件：$DestSig"
    Write-Host "  - 清单文件：$ManifestPath"
    Write-Host "  - 默认安装包：$(Join-Path $InstallerDir '年报通-Setup.exe')"
    Write-Host ""
    Write-Host "局域网一键托管示例：" -ForegroundColor Cyan
    Write-Host "  python -m http.server 8787 --directory dist-update"
    Write-Host "  # 或：npx serve dist-update -l 8787"
    Write-Host "SSH/SCP 推送到内网静态服务器示例：" -ForegroundColor Cyan
    Write-Host "  scp -r dist-update/* user@<YOUR_UPDATE_HOST>:/srv/nianbaotong-updates/"
    Write-Host ""
    Write-Host "客户端「设置与 MCP -> 应用更新」填入：$CleanBase/latest.json"
}
finally {
    Pop-Location
}
