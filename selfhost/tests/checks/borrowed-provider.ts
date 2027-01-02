// The provider of `cold_opaque_host_collection.hd`, whose list the program only
// lends: it is as it was when the pending call goes on.
export default {
  parent(label: boolean, values: string[]): number {
    if (!label || values.join(",") !== "one") {
      throw new Error("parent arguments lost");
    }
    return 35;
  },
  async child(label: string, values: string[]): Promise<number> {
    await new Promise((resolve) => setTimeout(resolve, 0));
    if (label !== "pending35" || values.join(",") !== "one") {
      throw new Error("pending borrowed collection changed");
    }
    return 7;
  },
};
