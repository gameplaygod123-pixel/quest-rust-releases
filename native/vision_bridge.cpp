// Narrow C ABI for OpenCV's native template matching. Rust owns the frames and workflows.
#include <opencv2/core.hpp>
#include <opencv2/imgproc.hpp>
#include <opencv2/geometry.hpp>
#include <opencv2/imgcodecs.hpp>
#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <mutex>
#include <string>

namespace {
std::once_flag configured;
void configure() {
    // Match the original bot's setting. Device workers already run in parallel.
    cv::setNumThreads(1);
    cv::setUseOptimized(true);
    cv::ipp::setUseIPP(true);
    cv::ipp::setUseIPP_NotExact(false);
}
}

extern "C" __declspec(dllexport) int gs_cv_init(char* info, std::size_t capacity) noexcept {
    if (info == nullptr || capacity == 0) return -1;
    try {
        std::call_once(configured, configure);
        const bool enabled = cv::ipp::useIPP();
        const std::string description = "OpenCV " + std::string(CV_VERSION)
            + " | Intel IPP " + std::string(enabled ? "ON " : "OFF ")
            + cv::ipp::getIppVersion()
            + " | OpenCV threads " + std::to_string(cv::getNumThreads());
        const std::size_t count = std::min(capacity - 1, description.size());
        std::memcpy(info, description.data(), count);
        info[count] = '\0';
        return enabled ? 1 : 0;
    } catch (...) {
        info[0] = '\0';
        return -2;
    }
}

extern "C" __declspec(dllexport) int gs_cv_match(
    const std::uint8_t* source, int roi_width, int roi_height, std::size_t source_stride,
    const std::uint8_t* pattern, int pattern_width, int pattern_height, int gray,
    float* scores, std::size_t score_count,
    float* best_score, int* best_x, int* best_y
) noexcept {
    if (!source || !pattern || pattern_width <= 0 || pattern_height <= 0 ||
        roi_width < pattern_width || roi_height < pattern_height ||
        source_stride < static_cast<std::size_t>(roi_width) * 3) {
        return -1;
    }
    const int result_width = roi_width - pattern_width + 1;
    const int result_height = roi_height - pattern_height + 1;
    const auto needed = static_cast<std::size_t>(result_width) * result_height;
    if ((scores && score_count < needed) ||
        (!scores && (!best_score || !best_x || !best_y))) {
        return -1;
    }

    try {
        std::call_once(configured, configure);
        cv::Mat roi(roi_height, roi_width, CV_8UC3, const_cast<std::uint8_t*>(source), source_stride);
        cv::Mat templ(pattern_height, pattern_width, CV_8UC3, const_cast<std::uint8_t*>(pattern));
        cv::Mat gray_roi, gray_templ;
        if (gray) {
            cv::cvtColor(roi, gray_roi, cv::COLOR_BGR2GRAY);
            cv::cvtColor(templ, gray_templ, cv::COLOR_BGR2GRAY);
            roi = gray_roi;
            templ = gray_templ;
        }

        cv::Mat result;
        if (scores) {
            result = cv::Mat(result_height, result_width, CV_32FC1, scores);
        }
        cv::matchTemplate(roi, templ, result, cv::TM_CCOEFF_NORMED);

        if (scores && result.data != reinterpret_cast<const std::uint8_t*>(scores)) {
            for (int y = 0; y < result_height; ++y) {
                std::memcpy(scores + static_cast<std::size_t>(y) * result_width,
                            result.ptr<float>(y), static_cast<std::size_t>(result_width) * sizeof(float));
            }
        }
        if (best_score && best_x && best_y) {
            double maximum;
            cv::Point location;
            cv::minMaxLoc(result, nullptr, &maximum, nullptr, &location);
            *best_score = static_cast<float>(maximum);
            *best_x = location.x;
            *best_y = location.y;
        }
        return 0;
    } catch (...) {
        return -2;
    }
}

extern "C" __declspec(dllexport) int gs_cv_convert(const uint8_t* src,int w,int h,int hsv,uint8_t* dst) noexcept {
    try {
        cv::Mat input(h,w,CV_8UC3,const_cast<uint8_t*>(src));
        cv::Mat output(h,w,hsv ? CV_8UC3 : CV_8UC1,dst);
        cv::cvtColor(input,output,hsv ? cv::COLOR_BGR2HSV : cv::COLOR_BGR2GRAY);
        return 0;
    } catch (...) { return -1; }
}
extern "C" __declspec(dllexport) int gs_cv_resize(const uint8_t* src,int w,int h,int ch,uint8_t* dst,int ow,int oh,int area) noexcept {
    try {
        cv::Mat input(h,w,CV_MAKETYPE(CV_8U,ch),const_cast<uint8_t*>(src));
        cv::Mat output(oh,ow,CV_MAKETYPE(CV_8U,ch),dst);
        cv::resize(input,output,cv::Size(ow,oh),0,0,area ? cv::INTER_AREA : cv::INTER_LINEAR);
        return 0;
    } catch (...) { return -1; }
}
struct Blob { int x,y,w,h; double area; };
extern "C" __declspec(dllexport) int gs_cv_blobs(const uint8_t* src,int w,int h,int kernel,int components,Blob* out,int cap) noexcept {
    try {
        cv::Mat input(h,w,CV_8UC1,const_cast<uint8_t*>(src)); cv::Mat mask;
        if (kernel != 0) cv::morphologyEx(input,mask,kernel > 0 ? cv::MORPH_CLOSE : cv::MORPH_OPEN,cv::Mat::ones(std::abs(kernel),std::abs(kernel),CV_8U));
        else mask=input.clone();
        std::vector<Blob> result;
        if (components) {
            cv::Mat labels,stats,centers;
            int n=cv::connectedComponentsWithStats(mask,labels,stats,centers,8,CV_32S);
            for(int i=1;i<n;i++) result.push_back({stats.at<int>(i,0),stats.at<int>(i,1),stats.at<int>(i,2),stats.at<int>(i,3),double(stats.at<int>(i,4))});
        } else {
            std::vector<std::vector<cv::Point>> contours;
            cv::findContours(mask,contours,cv::RETR_EXTERNAL,cv::CHAIN_APPROX_SIMPLE);
            for(auto& c:contours) { auto r=cv::boundingRect(c); result.push_back({r.x,r.y,r.width,r.height,cv::contourArea(c)}); }
        }
        int n=static_cast<int>(result.size()); if(n <= cap) std::copy(result.begin(),result.end(),out); return n;
    } catch (...) { return -1; }
}

extern "C" __declspec(dllexport) int gs_cv_decode(const uint8_t* data, size_t size, int* w, int* h, uint8_t* output, size_t capacity) noexcept {
    try {
        const cv::Mat encoded(1, static_cast<int>(size), CV_8UC1, const_cast<uint8_t*>(data));
        cv::Mat image=cv::imdecode(encoded, cv::IMREAD_COLOR);
        if(image.empty()) return -1;
        *w=image.cols; *h=image.rows;
        size_t needed=static_cast<size_t>(*w)*(*h)*3;
        if(output && capacity>=needed) {
            for(int y=0;y<*h;y++) std::memcpy(output+static_cast<size_t>(y)*(*w)*3,image.ptr(y),static_cast<size_t>(*w)*3);
        }
        return 0;
    } catch(...) {return -2;}
}

extern "C" __declspec(dllexport) int gs_cv_grid(uint8_t* data,int w,int h) noexcept {
    try {
        cv::Mat image(h,w,CV_8UC3,data);
        for(int x=0;x<w;x+=100) {
            cv::line(image,{x,0},{x,h},{0,255,255},x%500==0?2:1);
            cv::putText(image,std::to_string(x),{x+3,24},cv::FONT_HERSHEY_SIMPLEX,0.6,{0,255,255},2);
        }
        for(int y=0;y<h;y+=100) {
            cv::line(image,{0,y},{w,y},{0,255,255},y%500==0?2:1);
            cv::putText(image,std::to_string(y),{5,y-5},cv::FONT_HERSHEY_SIMPLEX,0.6,{0,255,255},2);
        }
        return 0;
    } catch(...) {return -1;}
}
