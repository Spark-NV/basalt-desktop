// Calls a C++ solution with each example and writes down what it returns, one line of JSON for each.
#include <bits/stdc++.h>
using namespace std;

struct ListNode {
    int val;
    ListNode *next;
    ListNode(int x = 0, ListNode *n = nullptr) : val(x), next(n) {}
};

struct TreeNode {
    int val;
    TreeNode *left, *right;
    TreeNode(int x = 0, TreeNode *l = nullptr, TreeNode *r = nullptr) : val(x), left(l), right(r) {}
};

namespace leet {
struct Text {
    const string &s;
    size_t at = 0;
    char peek() { return at < s.size() ? s[at] : '\0'; }
    bool take(char c) { return peek() == c && ++at; }
};

template <class T> enable_if_t<is_arithmetic_v<T>> read(Text &t, T &out) {
    if (t.s.compare(t.at, 4, "true") == 0) { out = T(1); t.at += 4; return; }
    if (t.s.compare(t.at, 5, "false") == 0) { out = T(0); t.at += 5; return; }
    size_t from = t.at;
    while (t.at < t.s.size() && strchr("+-.0123456789eE", t.s[t.at])) ++t.at;
    string number = t.s.substr(from, t.at - from);
    if constexpr (is_floating_point_v<T>) out = T(stold(number));
    else if constexpr (is_unsigned_v<T>) out = T(stoull(number));
    else out = T(stoll(number));
}

inline void read(Text &t, string &out) {
    out.clear();
    t.take('"');
    while (t.at < t.s.size() && !t.take('"')) {
        char c = t.s[t.at++];
        if (c == '\\') {
            c = t.s[t.at++];
            c = c == 'n' ? '\n' : c == 't' ? '\t' : c;
        }
        out += c;
    }
}

inline void read(Text &t, char &out) {
    string s;
    read(t, s);
    out = s.empty() ? ' ' : s[0];
}

inline void read(Text &t, ListNode *&out);
inline void read(Text &t, TreeNode *&out);

template <class T> void read(Text &t, vector<T> &out) {
    out.clear();
    t.take('[');
    while (t.at < t.s.size() && !t.take(']')) {
        T one{};
        read(t, one);
        out.push_back(one);
        t.take(',');
    }
}

inline void read(Text &t, ListNode *&out) {
    vector<int> values;
    read(t, values);
    out = nullptr;
    for (size_t i = values.size(); i--;) out = new ListNode(values[i], out);
}

inline void read(Text &t, TreeNode *&out) {
    vector<TreeNode *> nodes;
    t.take('[');
    while (t.at < t.s.size() && !t.take(']')) {
        if (t.s.compare(t.at, 4, "null") == 0) {
            t.at += 4;
            nodes.push_back(nullptr);
        } else {
            int v;
            read(t, v);
            nodes.push_back(new TreeNode(v));
        }
        t.take(',');
    }
    size_t next = 1;
    for (auto *n : nodes) {
        if (!n) continue;
        if (next < nodes.size()) n->left = nodes[next++];
        if (next < nodes.size()) n->right = nodes[next++];
    }
    out = nodes.empty() ? nullptr : nodes[0];
}

template <class T> enable_if_t<is_arithmetic_v<T>> show(ostream &o, const T &v) {
    if constexpr (is_same_v<T, bool>) o << (v ? "true" : "false");
    else if constexpr (is_floating_point_v<T>) o << setprecision(12) << v;
    else o << +v;
}

inline void show(ostream &o, const string &s) {
    o << '"';
    for (unsigned char c : s) {
        if (c == '"' || c == '\\') o << '\\' << c;
        else if (c < 32) o << "\\u00" << (c < 16 ? "0" : "1") << "0123456789abcdef"[c % 16];
        else o << c;
    }
    o << '"';
}

inline void show(ostream &o, const char &c) { show(o, string(1, c)); }

template <class T> void show(ostream &o, const vector<T> &values) {
    o << '[';
    for (size_t i = 0; i < values.size(); ++i) {
        if (i) o << ',';
        const T one = values[i];
        show(o, one);
    }
    o << ']';
}

inline void show(ostream &o, ListNode *const &head) {
    vector<int> values;
    for (auto *n = head; n && values.size() < 100000; n = n->next) values.push_back(n->val);
    show(o, values);
}

inline void show(ostream &o, TreeNode *const &root) {
    vector<string> out;
    deque<TreeNode *> row{root};
    while (!row.empty()) {
        auto *n = row.front();
        row.pop_front();
        out.push_back(n ? to_string(n->val) : "null");
        if (n) row.insert(row.end(), {n->left, n->right});
    }
    while (!out.empty() && out.back() == "null") out.pop_back();
    o << '[';
    for (size_t i = 0; i < out.size(); ++i) o << (i ? "," : "") << out[i];
    o << ']';
}

template <class T> void read_line(istream &in, T &out) {
    string line;
    getline(in, line);
    Text t{line};
    read(t, out);
}
}  // namespace leet

template <class R, class C, class... A> int check(R (C::*method)(A...)) {
    ifstream in("input.txt");
    ofstream out("results.txt");
    string line;
    getline(in, line);
    getline(in, line);
    for (int left = stoi(line); left--;) {
        getline(in, line);
        tuple<decay_t<A>...> given;
        apply([&](auto &...one) { (leet::read_line(in, one), ...); }, given);
        C solution;
        try {
            if constexpr (is_void_v<R>) {
                apply([&](auto &...one) { (solution.*method)(one...); }, given);
                leet::show(out, get<0>(given));
            } else {
                decay_t<R> got = apply([&](auto &...one) { return (solution.*method)(one...); }, given);
                leet::show(out, got);
            }
        } catch (const exception &e) {
            out << '!' << e.what();
        }
        out << '\n' << flush;
    }
    return 0;
}

template <class R, class C, class... A> int check(R (C::*method)(A...) const) {
    return check(reinterpret_cast<R (C::*)(A...)>(method));
}
