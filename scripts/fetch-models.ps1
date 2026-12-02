[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$models = Join-Path $PSScriptRoot '../src/Winshot/Resources/Models'
New-Item -ItemType Directory -Path $models -Force | Out-Null
$model = Join-Path $models 'isnet-general-use.onnx'
$download = "$model.download"
$converted = "$model.converted"
$expectedHash = 'FC16EBD8B0C10D971D3513D564D01E29'

try {
    if (Test-Path -LiteralPath $model) {
        $source = $model
    } else {
        Invoke-WebRequest -Uri 'https://github.com/danielgatis/rembg/releases/download/v0.0.0/isnet-general-use.onnx' -OutFile $download
        if ((Get-FileHash -LiteralPath $download -Algorithm MD5).Hash -ne $expectedHash) {
            throw 'The ISNet model download did not match the rembg checksum.'
        }
        $source = $download
    }

    # WINSHOT_PYTHON may point at an interpreter (e.g. a venv) that has onnx + onnxconverter-common.
    $python = if ($env:WINSHOT_PYTHON) { Get-Command $env:WINSHOT_PYTHON -ErrorAction SilentlyContinue } else { Get-Command python -ErrorAction SilentlyContinue }
    if ($python -and ($env:WINSHOT_PYTHON -or $python.Source -notlike '*\Microsoft\WindowsApps\*')) {
        $previousPreference = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        & $python.Source -c 'import onnx, onnxconverter_common' 2>$null
        $canConvert = $LASTEXITCODE -eq 0
        $ErrorActionPreference = $previousPreference
        if ($canConvert -and (Get-FileHash -LiteralPath $source -Algorithm MD5).Hash -eq $expectedHash) {
            # Compress weights for distribution. Cast back to float32 for the CPU
            # kernels and keep the graph's activations and input/output in float32.
            @'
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
'@ | & $python.Source - $source $converted
            if ($LASTEXITCODE -eq 0 -and (Test-Path -LiteralPath $converted)) {
                Move-Item -LiteralPath $converted -Destination $model -Force
                $source = $model
            } else {
                Write-Warning 'ISNet weight conversion failed. Keeping the float32 model.'
            }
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
