export default {
  name: "\u0417\u0430\u0431\u044b\u0442\u044b\u0435 \u0438\u0433\u0440\u0443\u0448\u043a\u0438",
  output: "./allure-report",
  historyPath: "./allure-history/history.jsonl",
  historyLimit: 20,
  plugins: {
    awesome: {
      options: {
        reportName: "\u0417\u0430\u0431\u044b\u0442\u044b\u0435 \u0438\u0433\u0440\u0443\u0448\u043a\u0438 test report",
        singleFile: false,
        reportLanguage: "en",
        groupBy: ["epic", "feature"],
      },
    },
  },
};
