[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$modelDirectory = Join-Path $PSScriptRoot '../src/Winshot/Resources/Models'
New-Item -ItemType Directory -Path $modelDirectory -Force | Out-Null

$catalog = @(
    @{
        # Background removal. rembg publishes MD5 checksums for its models.
        Name = 'ISNet'; File = 'isnet-general-use.onnx'; Algorithm = 'MD5'
        Hash = 'FC16EBD8B0C10D971D3513D564D01E29'
        Uri = 'https://github.com/danielgatis/rembg/releases/download/v0.0.0/isnet-general-use.onnx'
    },
    @{
        # Auto-Redact people. YOLOX publishes no checksums; this pins the release asset.
        Name = 'YOLOX-S'; File = 'yolox_s.onnx'; Algorithm = 'SHA256'
        Hash = 'C5C2D13E59AE883E6AF3B45DAEA64AF4833A4951C92D116EC270D9DDBE998063'
        Uri = 'https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_s.onnx'
    },
    @{
        # Auto-Redact faces. The release asset's SHA-256; the project publishes no checksums.
        Name = 'RetinaFace-MobileNetV2'; File = 'retinaface_mv2.onnx'; Algorithm = 'SHA256'
        Hash = '3CA44C045651CABEED1193A1FAE8946AD1F3A55DA8FA74B341FEAB5A8319F757'
        Uri = 'https://github.com/yakhyo/retinaface-pytorch/releases/download/v0.0.1/retinaface_mv2.onnx'
    },
    @{
        # Auto-Redact faces: proposes faces too small for RetinaFace, which then confirms them. The file's SHA-256
        # at a pinned libfacedetection.train commit.
        Name = 'YuNet-N'; File = 'yunet_n_dynamic.onnx'; Algorithm = 'SHA256'
        Hash = '104EE26C71D5C270CE79A6B3DCED91C91013260D29A6BF18F9296C5B8C4C2B12'
        Uri = 'https://raw.githubusercontent.com/ShiqiYu/libfacedetection.train/dca340aa082c71081a68d17db8e58b33a58a914b/onnx/yunet_n_dynamic.onnx'
    },
    @{
        # Auto-Redact All Text: PaddleOCR's PP-OCRv5 mobile text detector, as converted to ONNX by RapidOCR. The
        # file's SHA-256 at RapidOCR's pinned v3.4.0 model release.
        Name = 'PP-OCRv5 mobile detector'; File = 'ppocr_v5_mobile_det.onnx'; Algorithm = 'SHA256'
        Hash = '4D97C44A20D30A81AAD087D6A396B08F786C4635742AFC391F6621F5C6AE78AE'
        Uri = 'https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.4.0/onnx/PP-OCRv5/det/ch_PP-OCRv5_mobile_det.onnx'
    }
)

# Compress weights for distribution. Cast back to float32 for the CPU
# kernels and keep the graph's activations and input/output in float32.
$conversion = @'
import sys
import onnx
from onnx import TensorProto, helper
from onnxconverter_common.float16 import convert_tensor_float_to_float16

model = onnx.load(sys.argv[1])
graph = model.graph
casts = []
for weight in graph.initializer:
    if weight.data_type != TensorProto.FLOAT or len(weight.dims) < 2:
        continue
    original_name = weight.name
    weight.name = original_name + "_stored_fp16"
    convert_tensor_float_to_float16(weight, min_positive_val=0, max_finite_val=65504)
    casts.append(helper.make_node("Cast", [weight.name], [original_name], to=TensorProto.FLOAT))
nodes = casts + list(graph.node)
del graph.node[:]
graph.node.extend(nodes)
onnx.checker.check_model(model)
onnx.save(model, sys.argv[2])
'@

# WINSHOT_PYTHON may point at an interpreter (e.g. a venv) that has onnx + onnxconverter-common.
$python = if ($env:WINSHOT_PYTHON) { Get-Command $env:WINSHOT_PYTHON -ErrorAction SilentlyContinue } else { Get-Command python -ErrorAction SilentlyContinue }
$canConvert = $false
if ($python -and ($env:WINSHOT_PYTHON -or $python.Source -notlike '*\Microsoft\WindowsApps\*')) {
    $previousPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    & $python.Source -c 'import onnx, onnxconverter_common' 2>$null
    $canConvert = $LASTEXITCODE -eq 0
    $ErrorActionPreference = $previousPreference
}

foreach ($entry in $catalog) {
    $model = Join-Path $modelDirectory $entry.File
    $download = "$model.download"
    $converted = "$model.converted"
    try {
        if (Test-Path -LiteralPath $model) {
            $source = $model
        } else {
            Invoke-WebRequest -Uri $entry.Uri -OutFile $download
            if ((Get-FileHash -LiteralPath $download -Algorithm $entry.Algorithm).Hash -ne $entry.Hash) {
                throw "The $($entry.Name) model download did not match its checksum."
            }
            $source = $download
        }

        # Only the original download is converted; a model that matches no checksum is already FP16.
        if ($canConvert -and (Get-FileHash -LiteralPath $source -Algorithm $entry.Algorithm).Hash -eq $entry.Hash) {
            $conversion | & $python.Source - $source $converted
            if ($LASTEXITCODE -eq 0 -and (Test-Path -LiteralPath $converted)) {
                Move-Item -LiteralPath $converted -Destination $model -Force
                $source = $model
            } else {
                Write-Warning "$($entry.Name) weight conversion failed. Keeping the float32 model."
            }
        }
        if ($source -ne $model) {
            Move-Item -LiteralPath $source -Destination $model -Force
        }
        Get-Item -LiteralPath $model
    } finally {
        foreach ($temporary in $download, $converted) {
            if (Test-Path -LiteralPath $temporary) {
                Remove-Item -LiteralPath $temporary -Force
            }
        }
    }
}
