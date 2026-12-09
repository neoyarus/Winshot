# Winshot third-party notices

This inventory covers the libraries and assets distributed with the Windows x64 self-contained build. Project and license links identify the upstream sources.

## Components

- **AngleSharp** 1.7.3. MIT. Copyright (c) 2013–2026 AngleSharp. [AngleSharp](https://github.com/AngleSharp/AngleSharp)
- **Microsoft.ML.OnnxRuntime.DirectML** and **Microsoft.ML.OnnxRuntime.Managed** 1.24.4. MIT. Copyright (c) Microsoft Corporation. [ONNX Runtime](https://github.com/microsoft/onnxruntime)
- **NAudio.Wasapi** and **NAudio.Core** 3.3.0. MIT. Copyright (c) Mark Heath 2026. [NAudio](https://github.com/naudio/NAudio)
- **SharpGen.Runtime** and **SharpGen.Runtime.COM** 2.4.2-beta. MIT. Copyright (c) 2010–2017 Alexandre Mutel, 2017–2023 Jeremy Koritzinsky, 2023–2024 Amer Koleci. [SharpGenTools](https://github.com/SharpGenTools/SharpGenTools)
- **SkiaSharp** and **SkiaSharp.NativeAssets.Win32** 3.119.1. MIT. Copyright (c) 2015–2016 Xamarin, Inc. Copyright (c) 2017–2018 Microsoft Corporation. [SkiaSharp](https://github.com/mono/SkiaSharp)
- **Skia**, included in libSkiaSharp.dll. BSD 3-Clause. Copyright (c) 2011 Google Inc. All rights reserved. [Skia](https://github.com/google/skia)
- **System.Numerics.Tensors** 9.0.0 and **System.Speech** 10.0.0. MIT. Copyright (c) .NET Foundation and Contributors. Package copyright © Microsoft Corporation. All rights reserved. [.NET runtime](https://github.com/dotnet/runtime)
- **Vortice.Direct2D1**, **Vortice.Direct3D11**, **Vortice.DirectX**, **Vortice.DXGI**, and **Vortice.MediaFoundation** 3.8.3. MIT. Copyright (c) Amer Koleci and Contributors. [Vortice.Windows](https://github.com/amerkoleci/Vortice.Windows)
- **Vortice.Mathematics** 2.1.0. MIT. Copyright (c) Amer Koleci and Contributors. [Vortice.Mathematics](https://github.com/amerkoleci/Vortice.Mathematics)
- **ZXing.Net** 0.16.11. Apache 2.0. Copyright 2007 ZXing authors. C# port maintained by Michael Jahn. [ZXing.Net](https://github.com/micjahn/ZXing.Net)
- **ZXingCpp** 0.5.4 and **ZXing-C++** 3.2.0, shipped as Winshot.ZXing.Native.dll. Apache 2.0. Copyright 2016 ZXing authors. Copyright 2017–2026 Axel Waggershauser. [ZXing-C++](https://github.com/zxing-cpp/zxing-cpp)
- **libzint**, included in ZXing-C++. BSD 3-Clause. Copyright (C) 2009–2025 Robin Stuart and contributors. [Zint](https://github.com/zint/zint)
- **libzueci**, included in ZXing-C++. BSD 3-Clause. Copyright (C) 2022 gitlost. [libzueci](https://sourceforge.net/projects/libzueci/)
- **Arimo** Latin-1 font subset, included in libzint for SVG barcode output. Apache 2.0. Copyright 2013 Steve Matteson. [Bundled Arimo source and notice](https://github.com/zint/zint/blob/55541e139e62b9209b71cd9b0ba9010cec28b1d9/backend/fonts/normal_woff2.h)
- **OCR-B** EAN/UPC font subset, included in libzint for SVG barcode output. Unrestricted use and distribution under the upstream OCR-B terms. Copyright Matthew Skala (2011), based on work by Norbert Schwarz (1986, 2011). [Bundled OCR-B source and notice](https://github.com/zint/zint/blob/55541e139e62b9209b71cd9b0ba9010cec28b1d9/backend/fonts/upcean_woff2.h)
- **.NET runtime** (Microsoft.NETCore.App.Runtime.win-x64) and **WPF** (Microsoft.WindowsDesktop.App.Runtime.win-x64) 10.0.15. MIT, with the Windows binary exceptions below. Copyright (c) .NET Foundation and Contributors. All rights reserved. [.NET runtime](https://github.com/dotnet/runtime) · [WPF](https://github.com/dotnet/wpf)
- **MsQuic**, shipped as msquic.dll in the .NET runtime pack. MIT. Copyright (c) Microsoft Corporation. [MsQuic](https://github.com/microsoft/msquic)
- **.NET Windows runtime redistributables** coreclr.dll, Microsoft.DiaSymReader.Native.amd64.dll, PresentationNative_cor3.dll, vcruntime140_cor3.dll, and wpfgfx_cor3.dll. Microsoft .NET Library License. © Microsoft Corporation. All rights reserved. [.NET on Windows license information](https://github.com/dotnet/core/blob/main/license-information-windows.md) · [.NET Library License](https://dotnet.microsoft.com/en-us/dotnet_library_license.htm)
- **Windows SDK projection** Microsoft.Windows.SDK.NET.dll (Microsoft.Windows.SDK.NET.Ref 10.0.22621.57) and **D3D compiler redistributable** D3DCompiler_47_cor3.dll (Windows Desktop runtime pack). Microsoft Windows SDK License. © Microsoft Corporation. All rights reserved. [Windows SDK project](https://aka.ms/WinSDKProjectURL) · [Windows SDK License](https://learn.microsoft.com/legal/windows-sdk/license)
- **DirectML redistributable** DirectML.dll (Microsoft.AI.DirectML 1.15.4), which runs the models on a GPU when that is faster than the CPU. Microsoft Software License Terms for DirectX Machine Learning (DirectML). © Microsoft Corporation. All rights reserved. [DirectML](https://github.com/microsoft/DirectML) · [License terms](https://www.nuget.org/packages/Microsoft.AI.DirectML/1.15.4/License)
- **C#/WinRT runtime** WinRT.Runtime.dll, shipped in Microsoft.Windows.SDK.NET.Ref 10.0.22621.57. MIT. Copyright (c) Microsoft Corporation. [C#/WinRT](https://github.com/microsoft/CsWinRT)
- **Phosphor Icons**. MIT. Copyright (c) 2023 Phosphor Icons. [Phosphor Icons](https://phosphoricons.com/)
- **ISNet background-removal model** (isnet-general-use.onnx). Apache 2.0. Copyright attribution to Xuebin Qin and the DIS authors. rembg distributes the ONNX conversion. Winshot's build can store the model weights in FP16 while retaining FP32 inference. [DIS project](https://github.com/xuebinqin/DIS) · [rembg model release](https://github.com/danielgatis/rembg/releases/tag/v0.0.0)
- **YOLOX-S object-detection model** (yolox_s.onnx), used to find people for Auto-Redact. Apache 2.0. Copyright (c) 2021-2022 Megvii Inc. All rights reserved. Winshot's build can store the model weights in FP16 while retaining FP32 inference. [YOLOX](https://github.com/Megvii-BaseDetection/YOLOX) · [Model release](https://github.com/Megvii-BaseDetection/YOLOX/releases/tag/0.1.1rc0)
- **RetinaFace face-detection model** with a MobileNetV2 backbone (retinaface_mv2.onnx), used to find faces for Auto-Redact. MIT. Copyright (c) 2024 Yakhyokhuja Valikhujaev. Winshot's build can store the model weights in FP16 while retaining FP32 inference. [retinaface-pytorch](https://github.com/yakhyo/retinaface-pytorch) · [Model release](https://github.com/yakhyo/retinaface-pytorch/releases/tag/v0.0.1)
- **PP-OCRv5 mobile text-detection model** (ppocr_v5_mobile_det.onnx), used to find text for Auto-Redact. Apache 2.0. Copyright (c) 2020 PaddlePaddle Authors. RapidOCR (Apache 2.0, Copyright (c) RapidAI) distributes the ONNX conversion. Winshot's build can store the model weights in FP16 while retaining FP32 inference. [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR) · [RapidOCR model release](https://www.modelscope.cn/models/RapidAI/RapidOCR/files)
- **YuNet face-detection model** (yunet_n_dynamic.onnx), used to find small faces for Auto-Redact. BSD 3-Clause; see below. Copyright (c) 2022-2026, Shiqi Yu. Winshot's build can store the model weights in FP16 while retaining FP32 inference. [libfacedetection.train](https://github.com/ShiqiYu/libfacedetection.train/tree/dca340aa082c71081a68d17db8e58b33a58a914b)

The following upstream packages also provide notices for third-party code they incorporate. The notice files are in the corresponding NuGet packages.

- **ONNX Runtime** ships ThirdPartyNotices.txt. [Microsoft.ML.OnnxRuntime.DirectML 1.24.4](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime.DirectML/1.24.4)
- **DirectML** ships ThirdPartyNotices.txt. [Microsoft.AI.DirectML 1.15.4](https://www.nuget.org/packages/Microsoft.AI.DirectML/1.15.4)
- **SkiaSharp native assets** ship THIRD-PARTY-NOTICES.txt. [SkiaSharp.NativeAssets.Win32 3.119.1](https://www.nuget.org/packages/SkiaSharp.NativeAssets.Win32/3.119.1)
- **.NET runtime** ships THIRD-PARTY-NOTICES.TXT. [.NET runtime third-party notices](https://github.com/dotnet/runtime/blob/v10.0.15/THIRD-PARTY-NOTICES.TXT)

## MIT License

The MIT copyright notices are listed with the corresponding components above.

```
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Apache License 2.0

```
                                 Apache License
                           Version 2.0, January 2004
                        http://www.apache.org/licenses/

   TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION

   1. Definitions.

      "License" shall mean the terms and conditions for use, reproduction,
      and distribution as defined by Sections 1 through 9 of this document.

      "Licensor" shall mean the copyright owner or entity authorized by
      the copyright owner that is granting the License.

      "Legal Entity" shall mean the union of the acting entity and all
      other entities that control, are controlled by, or are under common
      control with that entity. For the purposes of this definition,
      "control" means (i) the power, direct or indirect, to cause the
      direction or management of such entity, whether by contract or
      otherwise, or (ii) ownership of fifty percent (50%) or more of the
      outstanding shares, or (iii) beneficial ownership of such entity.

      "You" (or "Your") shall mean an individual or Legal Entity
      exercising permissions granted by this License.

      "Source" form shall mean the preferred form for making modifications,
      including but not limited to software source code, documentation
      source, and configuration files.

      "Object" form shall mean any form resulting from mechanical
      transformation or translation of a Source form, including but
      not limited to compiled object code, generated documentation,
      and conversions to other media types.

      "Work" shall mean the work of authorship, whether in Source or
      Object form, made available under the License, as indicated by a
      copyright notice that is included in or attached to the work
      (an example is provided in the Appendix below).

      "Derivative Works" shall mean any work, whether in Source or Object
      form, that is based on (or derived from) the Work and for which the
      editorial revisions, annotations, elaborations, or other modifications
      represent, as a whole, an original work of authorship. For the purposes
      of this License, Derivative Works shall not include works that remain
      separable from, or merely link (or bind by name) to the interfaces of,
      the Work and Derivative Works thereof.

      "Contribution" shall mean any work of authorship, including
      the original version of the Work and any modifications or additions
      to that Work or Derivative Works thereof, that is intentionally
      submitted to Licensor for inclusion in the Work by the copyright owner
      or by an individual or Legal Entity authorized to submit on behalf of
      the copyright owner. For the purposes of this definition, "submitted"
      means any form of electronic, verbal, or written communication sent
      to the Licensor or its representatives, including but not limited to
      communication on electronic mailing lists, source code control systems,
      and issue tracking systems that are managed by, or on behalf of, the
      Licensor for the purpose of discussing and improving the Work, but
      excluding communication that is conspicuously marked or otherwise
      designated in writing by the copyright owner as "Not a Contribution."

      "Contributor" shall mean Licensor and any individual or Legal Entity
      on behalf of whom a Contribution has been received by Licensor and
      subsequently incorporated within the Work.

   2. Grant of Copyright License. Subject to the terms and conditions of
      this License, each Contributor hereby grants to You a perpetual,
      worldwide, non-exclusive, no-charge, royalty-free, irrevocable
      copyright license to reproduce, prepare Derivative Works of,
      publicly display, publicly perform, sublicense, and distribute the
      Work and such Derivative Works in Source or Object form.

   3. Grant of Patent License. Subject to the terms and conditions of
      this License, each Contributor hereby grants to You a perpetual,
      worldwide, non-exclusive, no-charge, royalty-free, irrevocable
      (except as stated in this section) patent license to make, have made,
      use, offer to sell, sell, import, and otherwise transfer the Work,
      where such license applies only to those patent claims licensable
      by such Contributor that are necessarily infringed by their
      Contribution(s) alone or by combination of their Contribution(s)
      with the Work to which such Contribution(s) was submitted. If You
      institute patent litigation against any entity (including a
      cross-claim or counterclaim in a lawsuit) alleging that the Work
      or a Contribution incorporated within the Work constitutes direct
      or contributory patent infringement, then any patent licenses
      granted to You under this License for that Work shall terminate
      as of the date such litigation is filed.

   4. Redistribution. You may reproduce and distribute copies of the
      Work or Derivative Works thereof in any medium, with or without
      modifications, and in Source or Object form, provided that You
      meet the following conditions:

      (a) You must give any other recipients of the Work or
          Derivative Works a copy of this License; and

      (b) You must cause any modified files to carry prominent notices
          stating that You changed the files; and

      (c) You must retain, in the Source form of any Derivative Works
          that You distribute, all copyright, patent, trademark, and
          attribution notices from the Source form of the Work,
          excluding those notices that do not pertain to any part of
          the Derivative Works; and

      (d) If the Work includes a "NOTICE" text file as part of its
          distribution, then any Derivative Works that You distribute must
          include a readable copy of the attribution notices contained
          within such NOTICE file, excluding those notices that do not
          pertain to any part of the Derivative Works, in at least one
          of the following places: within a NOTICE text file distributed
          as part of the Derivative Works; within the Source form or
          documentation, if provided along with the Derivative Works; or,
          within a display generated by the Derivative Works, if and
          wherever such third-party notices normally appear. The contents
          of the NOTICE file are for informational purposes only and
          do not modify the License. You may add Your own attribution
          notices within Derivative Works that You distribute, alongside
          or as an addendum to the NOTICE text from the Work, provided
          that such additional attribution notices cannot be construed
          as modifying the License.

      You may add Your own copyright statement to Your modifications and
      may provide additional or different license terms and conditions
      for use, reproduction, or distribution of Your modifications, or
      for any such Derivative Works as a whole, provided Your use,
      reproduction, and distribution of the Work otherwise complies with
      the conditions stated in this License.

   5. Submission of Contributions. Unless You explicitly state otherwise,
      any Contribution intentionally submitted for inclusion in the Work
      by You to the Licensor shall be under the terms and conditions of
      this License, without any additional terms or conditions.
      Notwithstanding the above, nothing herein shall supersede or modify
      the terms of any separate license agreement you may have executed
      with Licensor regarding such Contributions.

   6. Trademarks. This License does not grant permission to use the trade
      names, trademarks, service marks, or product names of the Licensor,
      except as required for reasonable and customary use in describing the
      origin of the Work and reproducing the content of the NOTICE file.

   7. Disclaimer of Warranty. Unless required by applicable law or
      agreed to in writing, Licensor provides the Work (and each
      Contributor provides its Contributions) on an "AS IS" BASIS,
      WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or
      implied, including, without limitation, any warranties or conditions
      of TITLE, NON-INFRINGEMENT, MERCHANTABILITY, or FITNESS FOR A
      PARTICULAR PURPOSE. You are solely responsible for determining the
      appropriateness of using or redistributing the Work and assume any
      risks associated with Your exercise of permissions under this License.

   8. Limitation of Liability. In no event and under no legal theory,
      whether in tort (including negligence), contract, or otherwise,
      unless required by applicable law (such as deliberate and grossly
      negligent acts) or agreed to in writing, shall any Contributor be
      liable to You for damages, including any direct, indirect, special,
      incidental, or consequential damages of any character arising as a
      result of this License or out of the use or inability to use the
      Work (including but not limited to damages for loss of goodwill,
      work stoppage, computer failure or malfunction, or any and all
      other commercial damages or losses), even if such Contributor
      has been advised of the possibility of such damages.

   9. Accepting Warranty or Additional Liability. While redistributing
      the Work or Derivative Works thereof, You may choose to offer,
      and charge a fee for, acceptance of support, warranty, indemnity,
      or other liability obligations and/or rights consistent with this
      License. However, in accepting such obligations, You may act only
      on Your own behalf and on Your sole responsibility, not on behalf
      of any other Contributor, and only if You agree to indemnify,
      defend, and hold each Contributor harmless for any liability
      incurred by, or claims asserted against, such Contributor by reason
      of your accepting any such warranty or additional liability.

   END OF TERMS AND CONDITIONS

   APPENDIX: How to apply the Apache License to your work.

      To apply the Apache License to your work, attach the following
      boilerplate notice, with the fields enclosed by brackets "[]"
      replaced with your own identifying information. (Don't include
      the brackets!)  The text should be enclosed in the appropriate
      comment syntax for the file format. We also recommend that a
      file or class name and description of purpose be included on the
      same "printed page" as the copyright notice for easier
      identification within third-party archives.

   Copyright [yyyy] [name of copyright owner]

   Licensed under the Apache License, Version 2.0 (the "License");
   you may not use this file except in compliance with the License.
   You may obtain a copy of the License at

       http://www.apache.org/licenses/LICENSE-2.0

   Unless required by applicable law or agreed to in writing, software
   distributed under the License is distributed on an "AS IS" BASIS,
   WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
   See the License for the specific language governing permissions and
   limitations under the License.
```

## Skia BSD 3-Clause License

```
Copyright (c) 2011 Google Inc. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * Neither the name of Google Inc. nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

--------------------------------------------------------------------------------
```

## libzint BSD 3-Clause License

```
Copyright (C) 2009-2025 Robin Stuart <rstuart114@gmail.com>

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

1. Redistributions of source code must retain the above copyright
   notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in the
   documentation and/or other materials provided with the distribution.
3. Neither the name of the project nor the names of its contributors
   may be used to endorse or promote products derived from this software
   without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
ARE DISCLAIMED.  IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
SUCH DAMAGE.
```

## libzueci BSD 3-Clause License

```
Copyright (C) 2022 gitlost

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice,
   this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.
3. Neither the name of the copyright holder nor the names of its contributors
   may be used to endorse or promote products derived from this software
   without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE
LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
POSSIBILITY OF SUCH DAMAGE.
```

## YuNet BSD 3-Clause License

```
Copyright (c) 2022-2026, Shiqi Yu <shiqi.yu@gmail.com>
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice,
   this list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors
   may be used to endorse or promote products derived from this software
   without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## OCR-B redistribution terms

```
Copyright Matthew Skala (2011), based on code by Norbert Schwarz (1986, 2011).

As far as the digitization in METAFONT input which I have developed, you may
freely use, modify, and/or distribute any of these files or the resulting
fonts, without limitation. A previous release of ocr-b only granted rights
for non-commercial use; that restriction is now lifted.
```
