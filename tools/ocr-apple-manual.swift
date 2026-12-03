// Local OCR for PDF pages whose text layer is missing or has broken glyphs.
import Foundation
import Vision
import ImageIO

while let line = readLine() {
    do {
        guard let data = line.data(using: .utf8),
              let input = try JSONSerialization.jsonObject(with: data) as? [String: String],
              let path = input["path"],
              let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
            throw NSError(domain: "OSBoxOCR", code: 1, userInfo: [NSLocalizedDescriptionKey: "Could not read page image"])
        }
        let request = VNRecognizeTextRequest()
        let fast = CommandLine.arguments.contains("--fast")
        let english = CommandLine.arguments.contains("--english")
        request.minimumTextHeight = 0.003
        request.recognitionLevel = fast ? .fast : .accurate
        request.usesLanguageCorrection = !fast
        request.automaticallyDetectsLanguage = !fast && !english
        if fast || english { request.recognitionLanguages = ["en-US"] }
        try VNImageRequestHandler(cgImage: image, options: [:]).perform([request])
        let observations: [[String: Any]] = (request.results ?? []).compactMap { observation in
            guard let text = observation.topCandidates(1).first else { return nil }
            let box = observation.boundingBox
            return ["text": text.string, "confidence": text.confidence,
                    "x": box.minX, "y": box.minY, "width": box.width, "height": box.height]
        }
        let output = try JSONSerialization.data(withJSONObject: ["observations": observations], options: [.sortedKeys])
        print(String(data: output, encoding: .utf8)!)
    } catch {
        let output = try! JSONSerialization.data(withJSONObject: ["error": error.localizedDescription])
        print(String(data: output, encoding: .utf8)!)
    }
    fflush(stdout)
}
