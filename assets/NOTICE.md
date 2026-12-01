# Third-party files

`face_detector.onnx` is MediaPipe's short-range face detector
(`blaze_face_short_range.tflite`, float16), converted to ONNX with `tflite2onnx`.
Copyright Google LLC, Apache License 2.0. Source:
https://storage.googleapis.com/mediapipe-models/face_detector/blaze_face_short_range/float16/latest/blaze_face_short_range.tflite

The conversion was checked against the original with TensorFlow Lite: outputs match to
within 0.0001.

`tests/pictures/*.rgb` are 128x128 raw RGB copies of scikit-image's `astronaut` and
`rocket` sample pictures (NASA, public domain).
